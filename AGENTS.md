# AGENTS.md

Compact guidance for OpenCode sessions in this repo. Prefer executable config and scripts over older prose.

## Repo Shape

- Main app: `clipper-app/` is a Tauri v2 app with vanilla TypeScript/Tailwind frontend and Rust backend.
- Rust workspace root `Cargo.toml` includes `clipper-app/src-tauri`, `clipper-app/tauri-plugin-clipper-secret`, and `clipper-app/tauri-plugin-clipper-share`, so Rust build outputs live under root `target/`.
- Website: `website/` is a separate static site package with its own `yarn.lock`, build script, and `.prettierrc`.
- Generated Tauri platform projects live under `clipper-app/src-tauri/gen/`; prefer editing Tauri/plugin source or config and regenerating.

## Commands

- App setup/dev: `cd clipper-app && yarn install && yarn tauri dev`.
- App frontend check/build: `cd clipper-app && yarn build` (`tsc && vite build`).
- App Rust check: `cd clipper-app/src-tauri && cargo check`.
- App Rust tests: `cd clipper-app/src-tauri && cargo test`; focused test: `cargo test <name>`.
- App Rust lints: `cd clipper-app/src-tauri && cargo clippy`.
- App formatting: `cd clipper-app && yarn format:fix`.
- Mobile dev/build: `cd clipper-app && yarn tauri android dev|build` or `yarn tauri ios dev|build`.
- Plugin JS bindings after `guest-js/` changes: `cd clipper-app/tauri-plugin-clipper-share && yarn build`; same for `tauri-plugin-clipper-secret`.
- Website: `cd website && yarn install && yarn build`; dev server: `yarn dev` on port 3000; format: `yarn format:fix`.
- No JS test script exists. Rust unit tests exist in backend modules; pairing/mobile/network behavior still needs manual multi-device testing.
- Worktree Cargo builds: set `CARGO_TARGET_DIR="$(git rev-parse --show-toplevel)/target"` (pointing to the main checkout's `target/`) so worktrees share one `target/` instead of duplicating build artifacts; `target/` and `clipper-app/src-tauri/gen/android/app/build` are safe to clean when disk space is tight.

## Entrypoints

- Frontend boot: `clipper-app/src/main.ts` initializes platform detection, app UI, share-intent handling, visibility changes, update checks.
- UI: `clipper-app/src/app.ts` is a single delegated-event-rendered `App` class; state lives in `src/state/store.ts`.
- IPC wrappers: `src/api/commands.ts` mirrors Rust commands; `src/api/events.ts` mirrors Rust-emitted event names.
- Backend boot: `src-tauri/src/lib.rs` registers Tauri plugins/commands, lifecycle handlers, network task, clipboard monitor, and event routing.
- Backend IPC: `src-tauri/src/commands.rs`; shared mutable state and vault flush helpers: `src-tauri/src/state.rs`.
- P2P behavior: `src-tauri/src/network/`; clipboard paths: `src-tauri/src/clipboard/`; crypto/pairing: `src-tauri/src/security/`; encrypted persistence: `src-tauri/src/vault/`.

## Tauri Patterns

- New command requires all three: Rust `#[tauri::command]` in `commands.rs`, registration in `lib.rs` `generate_handler!`, TS wrapper in `src/api/commands.ts`.
- New event requires Rust `app_handle.emit("event-name", payload)` and a typed listener entry in `src/api/events.ts`.
- Frontend user-facing Tauri calls should catch errors and format with `getErrorMessage()`.
- Keep command DTO casing intentional: Rust often uses snake_case internally; some DTOs use `#[serde(rename_all = "camelCase")]` for TS.

## Security And Sync Invariants

- Flush-on-write is mandatory for vault data. After mutating paired peers, clipboard history, or device identity, call the relevant `state.flush_*().await`; lifecycle flushes are only a safety net.
- Clipboard content is encrypted separately per paired peer with that peer's `shared_secret`; never reuse one ciphertext for multiple peers.
- Echo prevention depends on `ClipboardMonitor::set_last_hash()` on desktop and `ClipperSyncService.noteSelfClipboardWrite()` on Android (so `ClipperAccessibilityService` ignores SystemUI clipboard overlays after remote writes and avoids launching `ClipboardReadActivity` over fullscreen apps).
- `ready_peers` means protocol readiness for receiving clipboard messages, currently gossipsub subscription readiness, not just an open TCP connection.
- For user-triggered sharing/refresh, prefer awaitable `ensure_connected()` paths over fire-and-forget `reconnect_peers()` so UI messages reflect delivery state.
- Offline history buffer stores up to 20 recent clipboard items for 24 hours per recipient when paired peers lack direct LAN Wi-Fi connectivity; on reconnect, items <= 5 minutes old apply to the active clipboard while older items populate History without overwriting it.
- Reject or double-check unpaired peers in sync/request handlers; security review should look for missing paired checks.

## Platform Gotchas

- Desktop close hides to tray instead of quitting; desktop also has auto-start, updater, single-instance, and `CommandOrControl+Shift+D` focus shortcut wiring.
- Mobile outgoing clipboard uses the system share sheet via `tauri-plugin-clipper-share`; clipboard auto-monitoring is desktop-oriented.
- Mobile backgrounding drops connections. Visibility changes call `set_app_visibility`, flush vault data, reconnect peers, and process pending clipboard/share content on resume.
- If shared content arrives while the vault is locked, frontend stores it as `pendingShare` and sends after unlock.
- After `yarn tauri ios init`, rerun `cd clipper-app && ./tauri-plugin-clipper-share/scripts/setup-ios-share-extension.sh`; it requires `xcodegen` and rewrites generated Apple project files.
- iOS share extension testing needs a physical device; Simulator is not reliable for share extension behavior.

## Releases, CI, Signing & Promo Media

- **Repo & branches:** Public repo `https://github.com/mitiok2002/clipper`. Default/release branch is `main`; active development branch is `dev` (keep `main` fast-forwarded to `dev` before tagging releases).
- **Version bumping:** Run `./scripts/bump-version.sh <X.Y.Z>` — automatically updates `clipper-app/package.json`, `clipper-app/src-tauri/Cargo.toml`, `clipper-app/src-tauri/tauri.conf.json`, `website/downloads.json`, and `Cargo.lock`.
- **Releasing a new version:** Update `CHANGELOG.md` first, then run `./scripts/release.sh <X.Y.Z>` (or `--no-push` to inspect first) — bumps versions, runs `yarn build` + `cargo test`, commits, creates annotated tag `v<X.Y.Z>`, and pushes to GitHub.
- **GitHub Actions CI (`.github/workflows/ci.yml`):** Push/PR on `main`/`dev` runs `check-tests` (Ubuntu `yarn build` + `cargo test`) and `check-windows` (`cargo check --tests` to avoid Tauri v2 lib-test `0xc0000139` missing-manifest loader errors on Windows). Supports manual `workflow_dispatch` with `platform` (`windows`, `android`, `macos`, `all`).
- **GitHub Actions Release (`.github/workflows/release.yml`):** Triggered on `v*` tags (no Linux). Creates a Draft Release and uploads:
  - macOS `aarch64-apple-darwin` & `x86_64-apple-darwin` `.dmg` (uses ad-hoc `APPLE_SIGNING_IDENTITY="-"` unless Apple Developer secrets are configured; `tauri.macos.conf.json` keeps no hardcoded local identity),
  - Windows `x64` `.exe` (NSIS) & `.msi`,
  - Signed Android `arm64` `.apk` (signed using `ANDROID_KEYSTORE_BASE64`, `ANDROID_KEY_ALIAS`, `ANDROID_KEYSTORE_PASSWORD`, `ANDROID_KEY_PASSWORD` secrets and preinstalled `$ANDROID_HOME/cmdline-tools/latest/bin/sdkmanager` + NDK `27.3.13750724` + build-tools `36.0.0`).
- **Publishing a Draft Release via CLI:** `gh release edit <tag>` cannot resolve draft tags; fetch the release numeric ID via `gh api repos/mitiok2002/clipper/releases` and `PATCH` it with `draft: false` and `make_latest: "true"`.
- **Local macOS & Android release builds:**
  - macOS: detach any mounted `/Volumes/Clipper` first (`hdiutil detach -force "/Volumes/Clipper"`), run `yarn tauri build` with `BypassSandbox: true` if Keychain access is needed.
  - In-app updater signing & manifest: private signing key lives at `$HOME/.tauri/clipper-updater.key` (and GitHub secret `TAURI_SIGNING_PRIVATE_KEY`). For local macOS fallback release builds, export `TAURI_SIGNING_PRIVATE_KEY`, pass `--config src-tauri/tauri.updater.conf.json` to `yarn tauri build`, rename `Clipper.app.tar.gz` (+ `.sig`) to `Clipper_<ver>_aarch64.app.tar.gz` (+ `.sig`), upload assets, and run `node scripts/generate-latest-json.mjs --tag v<X.Y.Z> --upload` to regenerate `latest.json`.
  - Android: build with `JAVA_HOME="/Applications/Android Studio.app/Contents/jbr/Contents/Home"`, `ANDROID_HOME="$HOME/Library/Android/sdk"`, `NDK_HOME="$HOME/Library/Android/sdk/ndk/27.3.13750724"`, then `zipalign -p -f 4` (build-tools `36.0.0`) and `apksigner sign` using your local keystore (`$HOME/.android/clipper-release.keystore` and local password file outside the repo) so APK updates install cleanly over existing installs.
- **Promo video & README visuals:** Run `node scripts/render-promo.mjs` (`--quick` for logo & static cards only; source stage in `scripts/promo-stage.html`). Outputs `docs/assets/promo/clipper-demo.mp4` (`1280×720`, H.264) and `docs/assets/readme/{demo.gif,logo.png,panel-sync.png,panel-menubar.png,panel-security.png}`. Keep `promo-stage.html` focused on real user workflows across OS apps (copy/snip/send inside real apps, not internal Clipper UI) and keep `demo.gif <= 4.5 MB`.
- **Upstream attribution:** Clipper is a fork of DecentPaste v0.8.1 — always preserve `LICENSE`, `NOTICE`, and explicit DecentPaste attribution in `README.md`, `CHANGELOG.md`, and `Cargo.toml` authors.

## Style And Commits

- App and website Prettier configs are identical: single quotes, 120 width, trailing commas.
- Use `store.set`, `store.update`, and `store.subscribe` instead of ad hoc frontend globals.
- Use Conventional Commits when asked to commit: `feat|fix|refactor|docs|chore|style(<scope>): <description>`.
- Architecture changes belong in `ARCHITECTURE.md`; security/threat-model changes belong in `SECURITY.md`; minor fixes usually need no docs.
