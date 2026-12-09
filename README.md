# Clipper

[English](#english) | [Русский](#русский)

---

## English

**Clipper** is a cross-platform P2P clipboard, screenshot, and file sharing app for **macOS** and **Android**. It works directly over your local Wi-Fi network without cloud servers or accounts (a fork of [DecentPaste](https://github.com/decentpaste/decentpaste) built with **Tauri v2** and **libp2p**).

### Features

- **Real-time clipboard sync:** text and images (up to **12 MB**, with configurable compression).
- **Android screenshots straight to Mac clipboard:** automatically send new screenshots directly to the clipboard (`Clipboard`) for instant `⌘V`, `As file`, or `Clipboard & file`.
- **File transfers:** quick file sharing between paired devices with a native system folder picker.
- **24-hour offline history buffer:** up to 20 recent items are queued for offline devices and delivered once reconnected (items older than 5 minutes are added to **History** without overwriting the active OS clipboard).
- **macOS Menu Bar workflow:** lives in the **Menu Bar** (without a Dock icon) with a quick menu (`Send File…`, `Open Downloads Folder`, device status, 5-item `Recent` submenu, `Settings…`, `Quit`) and a configurable global shortcut (`⌘⇧D` by default).
- **End-to-end encryption:** **X25519** key exchange and **AES-256-GCM** encryption per paired peer; automatic local network discovery via **mDNS**.
- **Security & UI:** Light / Dark / System themes, English & Russian localization, optional screen lock (**PIN code**, **Touch ID** on macOS, **Biometrics** on Android) without resetting the vault, and skipping password-manager secrets.

### Quick Install & First Setup

#### 1. macOS

1. Download the `.dmg` image (e.g. `Clipper_0.8.1_aarch64.dmg`) and drag **Clipper.app** into **Applications**.
2. On first launch of an unsigned local build, macOS Gatekeeper may block the app:
   - Open **System Settings → Privacy & Security** and click **Open Anyway**, **or** run in Terminal:
     ```bash
     xattr -cr /Applications/Clipper.app
     ```
3. Launch **Clipper**, enter a device name (visible to your other devices), and finish setup.
4. The Clipper icon appears in the **Menu Bar** at the top right. Optionally enable **Launch at login** under **Settings → System**.

> App data and the encrypted vault on macOS are stored at:
> `~/Library/Application Support/io.github.mitiok2002.clipper`

#### 2. Android

> Because the Android build is installed manually from an `.apk` (sideload), Android requires allowing installation and enabling the Accessibility Service for background clipboard monitoring.

1. Download the `.apk` (e.g. `Clipper-0.8.1-arm64-release.apk`) and open it on your phone.
2. If **Google Play Protect** shows a warning for an unrecognized developer, tap **More details → Install anyway** (the `.idsig` file is not needed for installation).
3. Open **Clipper** and enter a device name.
4. **Enable Accessibility Service** (required on Android 10+ to read copied text in the background):
   1. On the Clipper Home banner, tap **Open Accessibility**.
   2. Find **Clipper** under downloaded services and attempt to toggle it on once — Android will block it and show a restricted-settings warning (this is expected). Tap OK and return to Clipper.
   3. On the same banner, tap **App Info**:
      - **Stock Android / Pixel / Samsung:** tap the **⋮** menu in the top-right corner of App Info → **Allow restricted settings**.
      - **OnePlus (OxygenOS) / Realme / OPPO:** scroll to the bottom of App Info and enable **Allow restricted settings** (the toggle only appears after attempting step 2).
   4. Tap **Open Accessibility** again and enable **Clipper**. You can also check its status anytime under **Settings → System → Accessibility Service**.
5. **Recommended for reliable background sync:** open **App Info → Battery** and select **Unrestricted** (disable battery optimization), and allow autostart if your device OEM restricts background apps.

#### 3. Pairing Devices

1. Make sure your Mac and Android phone are on the **same local Wi-Fi network** (with client/AP isolation disabled).
2. Keep Clipper open on both devices and go to **Devices → Discovered Devices**.
3. Tap **Pair** next to the other device.
4. Verify the 6-digit code in **Confirm PIN** matches on both screens and confirm pairing.

Once paired, copied text and images sync automatically.

### Build from Source

Prerequisites: Node.js + Yarn, Rust toolchain, Android SDK / NDK (for Android), and Xcode Command Line Tools (for macOS).

```bash
git clone https://github.com/mitiok2002/clipper.git
cd clipper/clipper-app
yarn install
```

```bash
# Development mode (desktop)
yarn tauri dev

# Frontend type-check & build (TypeScript + Vite)
yarn build

# Rust backend tests
cd src-tauri && cargo test

# Release build for macOS (.app + .dmg)
yarn tauri build

# Release APK build for Android (aarch64)
yarn tauri android build --apk --target aarch64
```

### Documentation & License

- [ARCHITECTURE.md](ARCHITECTURE.md) — application architecture and sync protocol.
- [SECURITY.md](SECURITY.md) — threat model and end-to-end encryption details.
- License: [Apache-2.0](LICENSE).
- Built as a fork of **DecentPaste**, powered by **Tauri v2** and **libp2p**.

---

## Русский

**Clipper** — кроссплатный P2P-менеджер общего буфера обмена, скриншотов и файлов для **macOS** и **Android**. Работает напрямую по локальной Wi-Fi сети без облачных серверов и аккаунтов (форк [DecentPaste](https://github.com/decentpaste/decentpaste) на базе **Tauri v2** и **libp2p**).

### Основные возможности

- **Синхронизация буфера обмена в реальном времени:** текст и изображения (до **12 МБ**, с настраиваемым сжатием).
- **Скриншоты с Android прямо в буфер Mac:** автоматическая отправка новых скриншотов сразу в буфер обмена (`В буфер`) для мгновенного `⌘V`, `Как файл` или `В буфер и файлом`.
- **Передача файлов:** быстрая отправка файлов между связанными устройствами с выбором папки загрузки через системный диалог.
- **Офлайн-буфер истории (24 часа):** до 20 последних записей сохраняются для офлайн-устройств и доезжают после восстановления связи (записи старше 5 минут попадают в **Историю**, не перезаписывая текущий буфер обмена).
- **Удобный доступ на macOS:** приложение живёт в **Menu Bar** (без иконки в Dock) с меню быстрого доступа (`Отправить файл…`, `Открыть папку загрузки`, статус устройств, `Недавнее` на 5 записей, `Настройки…`, `Выход`) и настраиваемой глобальной горячей клавишей (по умолчанию `⌘⇧D`).
- **Сквозное шифрование (E2E):** обмен ключами по **X25519** и шифрование **AES-256-GCM** отдельно для каждого связанного устройства; автоматическое обнаружение в локальной сети через **mDNS**.
- **Безопасность и интерфейс:** светлая / тёмная / системная темы, русский и английский языки, опциональная блокировка экрана (**PIN-код**, **Touch ID** на macOS, **Отпечаток** на Android) без сброса хранилища, пропуск паролей из буфера.

### Быстрая установка и первичная настройка

#### 1. macOS

1. Скачайте образ `.dmg` (например, `Clipper_0.8.1_aarch64.dmg`) и перетащите **Clipper.app** в папку **Программы (Applications)**.
2. При первом запуске неподписанного локального билда macOS Gatekeeper может заблокировать приложение:
   - Откройте **Системные настройки → Конфиденциальность и безопасность** и нажмите **«Всё равно открыть»**, **или** выполните в Терминале:
     ```bash
     xattr -cr /Applications/Clipper.app
     ```
3. Запустите **Clipper**, введите имя устройства (оно будет видно на телефоне) и завершите настройку.
4. Иконка Clipper появится в строке меню (**Menu Bar**) справа вверху. При желании включите **«Запускать при входе»** в **Настройки → Система**.

> Данные и зашифрованное хранилище на macOS лежат в:
> `~/Library/Application Support/io.github.mitiok2002.clipper`

#### 2. Android

> На Android приложение устанавливается из `.apk` вручную (sideload), поэтому система потребует разрешить установку и включить Спецвозможности для фонового отслеживания буфера.

1. Скачайте `.apk` (например, `Clipper-0.8.1-arm64-release.apk`) и откройте файл на телефоне.
2. Если **Google Play Защита** покажет предупреждение о неизвестном разработчике, нажмите **Подробнее → Всё равно установить** (файл `.idsig` для установки не требуется).
3. Откройте **Clipper** и задайте имя устройства.
4. **Включите Спецвозможности (Accessibility Service)** — без этого Android 10+ не позволяет читать буфер обмена в фоне:
   1. На главном экране Clipper в баннере нажмите **«Открыть спецвозможности»**.
   2. Найдите **Clipper** в списке скачанных сервисов и **попробуйте один раз включить переключатель** — Android заблокирует настройку и покажет предупреждение об ограниченном доступе (так и должно быть). Нажмите **ОК** и вернитесь в Clipper.
   3. В том же баннере Clipper нажмите **«О приложении»**:
      - **Чистый Android / Pixel / Samsung:** нажмите меню **⋮** в правом верхнем углу экрана «О приложении» → **«Разрешить настройки с ограниченным доступом»**.
      - **OnePlus (OxygenOS) / Realme / OPPO:** пролистайте экран «О приложении» в самый низ и включите тумблер **«Разрешить настройки с ограниченным доступом»** (пункт появляется только после попытки из шага 2).
   4. Снова нажмите **«Открыть спецвозможности»** и включите сервис **Clipper**. Статус сервиса также всегда виден в **Настройки → Система → Спецвозможности**.
5. **Рекомендуется для стабильной работы в фоне:** в экране **«О приложении» → Батарея** выберите **«Не ограничивать»** (без оптимизации батареи) и разрешите автозапуск, если оболочка телефона ограничивает фоновые приложения.

#### 3. Сопряжение устройств

1. Убедитесь, что Mac и Android находятся в **одной локальной Wi-Fi сети** (и на роутере не включена изоляция клиентов / AP Isolation).
2. Держите Clipper открытым на обоих устройствах и перейдите во вкладку **Устройства → Найденные устройства**.
3. Нажмите **«Связать»** рядом с нужным устройством.
4. Сверьте 6-значный код в окне **«Подтвердите PIN»** на обоих экранах и подтвердите сопряжение.

После этого текстовый буфер и изображения начнут синхронизироваться автоматически.

### Сборка из исходников

Требования: Node.js + Yarn, Rust toolchain, Android SDK / NDK (для Android), Xcode Command Line Tools (для macOS).

```bash
git clone https://github.com/mitiok2002/clipper.git
cd clipper/clipper-app
yarn install
```

```bash
# Режим разработки (desktop)
yarn tauri dev

# Проверка и сборка фронтенда (TypeScript + Vite)
yarn build

# Тесты Rust-бэкенда
cd src-tauri && cargo test

# Релизная сборка для macOS (.app + .dmg)
yarn tauri build

# Релизная сборка APK для Android (aarch64)
yarn tauri android build --apk --target aarch64
```

### Документация и лицензия

- [ARCHITECTURE.md](ARCHITECTURE.md) — архитектура приложения и протокола синхронизации.
- [SECURITY.md](SECURITY.md) — модель угроз и устройство сквозного шифрования.
- Лицензия: [Apache-2.0](LICENSE).
- Основано на проекте **DecentPaste**, с использованием **Tauri v2** и **libp2p**.
