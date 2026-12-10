# Changelog

All notable changes to **Clipper** are documented in this file.

## [0.9.1]

### Added

- **Image Thumbnails in History:** Clipboard history now displays compact `56×56` JPEG thumbnails (~3–8 KB, stored in the encrypted vault) instead of a generic icon, with automatic privacy blur/mask support when **Hidden** mode is active.
- **Click-to-Preview Lightbox:** Clicking any image thumbnail opens a clean preview modal (loading full resolution from memory when cached, with a **Copy** button, `Esc`/backdrop dismiss, and auto-close on lock or privacy hide).
- **Larger In-Memory Image Cache:** Increased cached full-resolution history images from 5 to 10 for re-copying and full-resolution previews.

## [0.9.0]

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
