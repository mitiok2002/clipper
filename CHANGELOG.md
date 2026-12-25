# Changelog

All notable changes to **Clipper** are documented in this file.

## [0.10.0] - 2026-12-25

### Added

- **Internet & Mobile LTE P2P Sync (`iroh` QUIC):** Replaced `libp2p` with `iroh` (QUIC + TLS 1.3) for seamless real-time sync both on local Wi-Fi (LAN) and across different networks via direct P2P hole-punching or encrypted QUIC relay fallback (works over mobile LTE too), using DNS-over-HTTPS resolution.
- **One-Time Internet Invite Codes (`CLP1-...`):** Pair devices across different networks using single-use invite codes (valid for 15 minutes) inside **Devices → + Add**.
- **Local Network Only Toggle:** New switch in **Settings → Network** disables relays and external discovery so all traffic stays strictly on your Wi-Fi network.
- **Live Connection Type Badges:** Paired device cards now display real-time `LAN`, `P2P`, or `Relay` connection badges.
- **Incoming Pairing Notifications:** Android shows high-priority heads-up notifications when a pairing request arrives in the background; desktop brings the main window to the front automatically.

### Changed

- **Redesigned Devices Tab:** Cleaner hierarchy for 0-paired and 1+-paired states with a unified `+ Add` adaptive bottom sheet for nearby discovery and invite codes.
- **One-Time Re-Pairing Required:** Upgrading from `0.9.x` requires re-pairing your devices once due to the transport switch from `libp2p` to `iroh` (local clipboard history and settings are preserved).

### Fixed

- **Human-Readable Pairing & Invite Errors:** Replaced raw protocol errors with clear localized (`EN` / `RU`) messages across pairing and invite-code flows.
- **LTE Whitelist & Network-Switch Reliability:** Switched `iroh` to classical `X25519` (`tls-ring`) single-packet QUIC handshakes, kept concurrent peer connections alive during simultaneous dials, prioritized control and text messages ahead of large screenshots/files, switched to targeted per-peer clipboard delivery, and added automatic reconnection on Wi-Fi↔LTE switches.

## [0.9.6] - 2026-12-22

### Added

- **Adaptive Bottom Sheets with Swipe-to-Dismiss:** All 6 dialog modals (Clear History, Reset App, Unpair Device, File Recipient Picker, Pairing PIN, and What's New) now slide up from the bottom on phones and narrow windows (`<= 540px`) with a grab handle, safe-area inset padding, `1:1` swipe-down-to-dismiss gesture (supporting velocity flicks and upward rubber-banding), and backdrop/Esc dismissal, while staying centered on wide desktop screens. Image Lightbox remains centered on all sizes with smooth enter/exit transitions and focus restoration.
- **History Card-to-Top Animation with Auto-Scroll:** Re-copying an older clipboard entry now smoothly glides the promoted card to the top of History (above sibling cards sliding down) with its green checkmark preserved, and smoothly scrolls the list up to follow it (background sync items never move your scroll position).

### Changed

- **Mobile-Native Touch & Viewport Polish:** Eliminated sticky `:hover` states on touch devices (including light theme), removed tap-highlight flashes, added `100dvh` viewport sizing with Android 9 `100vh` fallback, `overscroll-behavior` containment, safe-area padding on headers/toasts/banners/modals, `16px` touch input font sizes with keyboard hints (`enterkeyhint`), dynamic `<meta name="theme-color">` syncing, and control-only text selection protection (keeping history text selectable).
- **Smoother Motion, Island Reveal & Lower GPU Load:** Added unified motion tokens, smoother edge-anchored drop island reveals (`260ms`) and softened file-drop overlays, GPU-composited `scaleX`/`scaleY` progress bars patched in place without resetting the spinner, interruptible toast reconciliation, tactile `:active` press feedback across buttons and tabs, refined `prefers-reduced-motion` support, and removed idle background orb/badge animations in dark mode.

### Fixed

- **macOS Dock Hiding & Window Reopen:** Set `LSUIElement` in `Info.plist` so Clipper stays strictly in the Menu Bar without cluttering the Dock or `⌘+Tab`, and handled `RunEvent::Reopen` so relaunching from Spotlight or Applications reliably opens the main window.

## [0.9.5] - 2026-12-20

### Added

- **Redesigned In-App Release Notes & "What's New" Modal:** Update cards in **Settings → About** and the **Home** banner now show clean category-dotted highlight titles instead of raw Markdown, with a dedicated scrollable **What's new** modal grouping changes by localized category badges, a direct **View on GitHub** link, and live download progress in the footer.

### Fixed

- **Windows Clipboard Preserved After Screenshots:** Eliminated the Win32 `OpenClipboard` lock contention during PNG/DIB decoding by copying raw image bytes under a sub-millisecond clipboard lock, adding a brief 350 ms settle window before reading new images, and decoding off-lock — fixing screenshots from **Yandex Disk** and **Windows Snipping Tool** (`Win + Shift + S`) disappearing from `Ctrl + V` and `Win + V`.
- **Android Cold-Start Accessibility Banner Flash:** Wait for the first real status report from `ClipperSyncService` before showing the "Enable Accessibility" banner on Android startup and cut initial sync-service socket retry latency from 2000 ms to 250 ms.

## [0.9.4] - 2026-12-17

### Added

- **Online-Only File Sending & Multi-Device Recipient Picker (macOS, Windows, Android):** Files now target only currently online paired devices; when 2+ paired devices are online, a checkbox picker on desktop (drop island, window drop, tray) and a multi-select dialog in Android Share Sheet let you pick exact recipients (1 online device sends immediately).
- **Live Device Status & Unpair Confirmation:** Paired devices in the **Devices** tab now show real-time **Connected** / **Offline** indicators, online-first sorting, and an online count badge, while unpairing prompts for confirmation instead of removing immediately.
- **1-Click File Received Actions (Desktop & Android):** Desktop shows a compact completion capsule on file arrival with **In Finder** / **In Folder** (primary) and **Open** buttons plus hover-pausing auto-dismiss; Android replaces brief save toasts with a high-priority system notification offering **Open** and **Downloads** actions.
- **Upgraded Android 16+ Live Alerts:** Status-bar transfer capsule now shows compact device name + progress (`Mac · 68%`) with directional upload/download icons, and the expanded `Notification.ProgressStyle` card adds direction subtext, clean filename, and live ETA.

### Fixed

- **History Re-Copy Sync Across Devices:** Clicking **Copy** on any entry in Clipboard History (card, image lightbox, or desktop tray menu) now copies locally with echo suppression and syncs the entry to online paired devices while lifting it to the top of History.
- **Android 9 & Legacy WebView Compatibility:** Added isolated Android 9 (`API 28`) screenshot scanning, legacy Downloads saving (`Download/Clipper`), `ProcessLifecycleOwner` initialization guard, and conditional `main-legacy.css` fallback for WebView 83 without affecting Android 10–17 or desktop.

## [0.9.3] - 2026-12-14

### Added

- **Desktop File Drop Island (macOS & Windows):** Compact pure-black floating drop island (`244×60 px` top notch / `66×168 px` side shelves on macOS, `244×42 px` bottom / `66×168 px` side shelves on Windows) with 3 selectable screen edges in **Settings → Files**, live hover preview, horizontal or bottom-to-top vertical progress bar, cancel control, and manual **Drop Zone** Menu Bar / tray entry. On macOS it appears automatically on the screen under the cursor when dragging files (without requiring Accessibility or Input Monitoring permissions).
- **Android 16+ Native Live Updates:** Uses the official Android 16+ **Live Updates** API (`Notification.ProgressStyle`, `setShortCriticalText`, and `POST_PROMOTED_NOTIFICATIONS`) on a silent default-importance channel so ongoing file transfers appear natively around the system camera island on Android 16+/17 devices (with an on/off toggle in **Settings → Files** visible only on Android 16+).

### Fixed

- **Preserve `.md` & `.log` Extensions on Android:** Removed `text/plain` MIME mapping for `.md` and `.log` in `guess_mime` and added `MimeTypeMap` mismatch sanitization in `ClipperSyncService` so Android `MediaStore` / `DocumentsProvider` no longer appends an extra `.txt` suffix when saving received files.

## [0.9.2] - 2026-12-11

### Added

- **In-App Updates (macOS, Windows, Android):** Built-in update checker and installer powered by signed Tauri updater artifacts (`tauri-plugin-updater`) on desktop and SHA-256 verified 1-tap APK installation on Android, with silent periodic checks, Settings manual check, Dashboard banner, tray menu entry, and live download progress.
- **Encrypted History Image Persistence:** Optional **Save images in history** setting (`Settings → Clipboard`) stores full-resolution history images individually encrypted with AES-256-GCM on disk (`history_images/`) strictly bounded by `History limit`, automatically pruning images when older entries age out, limit decreases, history is cleared, or the toggle is turned off.
- **Automated Updater Manifest Pipeline:** GitHub Actions release workflow now signs desktop updater bundles, publishes Android APK SHA-256 checksums, and automatically builds `latest.json` from `CHANGELOG.md`.

## [0.9.1] - 2026-12-10

### Added

- **Image Thumbnails in History:** Clipboard history now displays compact `56×56` JPEG thumbnails (~3–8 KB, stored in the encrypted vault) instead of a generic icon, with automatic privacy blur/mask support when **Hidden** mode is active.
- **Click-to-Preview Lightbox:** Clicking any image thumbnail opens a clean preview modal (loading full resolution from memory when cached, with a **Copy** button, `Esc`/backdrop dismiss, and auto-close on lock or privacy hide).
- **Larger In-Memory Image Cache:** Increased cached full-resolution history images from 5 to 10 for re-copying and full-resolution previews.

## [0.9.0] - 2026-12-10

First public release of **Clipper**, a fork of [DecentPaste](https://github.com/decentpaste/decentpaste) v0.8.1 built with Tauri v2 and libp2p.

### Highlights & Additions over DecentPaste v0.8.1

- **Desktop Menu Bar & System Tray:** Runs cleanly in the macOS Menu Bar (without a Dock icon) and Windows System Tray with quick actions (`Send File…`, `Open Downloads Folder`, device status, 5-item `Recent` submenu, `Settings…`, `Quit`) and a configurable global shortcut (`⌘⇧D` on macOS / `Ctrl+Shift+D` on Windows).
- **Two-Way Screenshot & Image Sync:** Automatically captures and sends new Android screenshots directly to paired **macOS** and **Windows** devices (`Clipboard` for instant `⌘V` / `Ctrl+V`, `As file`, or `Clipboard & file`), while desktop clipboard screenshots and images (up to 12 MB, with compression) sync back to Android and other paired peers.
- **Encrypted File Transfers:** Chunked, resumable P2P file transfers with live progress, cancel support, and native OS folder pickers for saving downloads.
- **24-Hour Offline History Sync:** When paired devices have no direct Wi-Fi connection, buffers up to 20 recent clipboard entries for 24 hours and delivers them upon reconnecting to the same local Wi-Fi network; entries older than 5 minutes populate History without overwriting the active OS clipboard.
- **Themes & Localization:** Light, Dark, and System themes with a header switcher, plus full English and Russian (`EN`/`RU`) UI localization.
- **Screen Lock & Biometrics:** Optional screen lock with PIN code, Touch ID on macOS, Android Biometrics, and Windows Hello without resetting the encrypted vault, plus wall-clock auto-lock across sleep/tray hide and unsigned macOS device-key fallback.
- **Windows Desktop Support:** Clipboard image sync, native Windows file/folder dialogs, polished system tray integration, and Windows Hello unlock.
- **Android Background & Accessibility UX:** Reactive Android Accessibility Service banner with restricted-settings guidance, OxygenOS clipboard overlay detection, and reliable background reconnection.
- **Automated CI Release Pipeline:** GitHub Actions release builds for macOS (Apple Silicon & Intel), Windows, and Android APK.

[0.10.0]: https://github.com/mitiok2002/clipper/compare/v0.9.6...v0.10.0
[0.9.6]: https://github.com/mitiok2002/clipper/compare/v0.9.5...v0.9.6
[0.9.5]: https://github.com/mitiok2002/clipper/compare/v0.9.4...v0.9.5
[0.9.4]: https://github.com/mitiok2002/clipper/compare/v0.9.3...v0.9.4
[0.9.3]: https://github.com/mitiok2002/clipper/compare/v0.9.2...v0.9.3
[0.9.2]: https://github.com/mitiok2002/clipper/compare/v0.9.1...v0.9.2
[0.9.1]: https://github.com/mitiok2002/clipper/compare/v0.9.0...v0.9.1
[0.9.0]: https://github.com/mitiok2002/clipper/releases/tag/v0.9.0
