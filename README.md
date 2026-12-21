<p align="center"><img src="docs/assets/readme/logo.png" width="96" alt="Clipper logo"></p>

<h1 align="center">Clipper</h1>

<p align="center">
  Cross-platform P2P clipboard, screenshot, and file sharing for <strong>macOS</strong>, <strong>Windows</strong>, and <strong>Android</strong>.<br>
  Direct over local Wi-Fi — no cloud servers, no accounts.
</p>

<p align="center">
  <a href="#download">Download</a> ·
  <a href="#features">Features</a> ·
  <a href="#private-by-default">Privacy</a> ·
  <a href="CHANGELOG.md">Changelog</a> ·
  <a href="#русский">Русский</a>
</p>

<p align="center">
  <a href="https://github.com/mitiok2002/clipper/releases"><img src="https://img.shields.io/github/v/release/mitiok2002/clipper?label=release&color=14b8a6" alt="Release"></a>
  <a href="https://github.com/mitiok2002/clipper/releases"><img src="https://img.shields.io/github/downloads/mitiok2002/clipper/total?color=14b8a6" alt="Downloads"></a>
  <a href="https://github.com/mitiok2002/clipper/actions/workflows/ci.yml"><img src="https://github.com/mitiok2002/clipper/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI"></a>
  <img src="https://img.shields.io/badge/platforms-macOS%20%C2%B7%20Windows%20%C2%B7%20Android-0d9488" alt="Platforms: macOS, Windows, Android">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-Apache--2.0-blue" alt="License: Apache-2.0"></a>
</p>

<p align="center"><img src="docs/assets/readme/demo.gif" width="760" alt="Clipper demo"></p>

<p align="center">
  <img src="docs/assets/readme/panel-sync.png" width="260" alt="Real-time clipboard and screenshot sync across macOS, Windows, and Android">
  <img src="docs/assets/readme/panel-menubar.png" width="260" alt="macOS Menu Bar dropdown and encrypted file transfers with live progress">
  <img src="docs/assets/readme/panel-security.png" width="260" alt="Light and Dark themes with PIN, Touch ID, Biometrics, and E2E encryption">
</p>

---

## English

> Clipper started as a personal project to solve seamless clipboard syncing across **Android**, **macOS**, and **Windows**.
>
> Real-time sync works over the **same local Wi-Fi network**, though devices don't need to be online at the same time: if another device is asleep or away, recent copies stay queued for **24 hours** and arrive automatically once it reconnects to the same Wi-Fi. Along the way, it also solved fast file transfers between devices. No cloud storage or third-party servers — strictly direct, encrypted device-to-device transfer.

### Download

Grab the latest installers and packages from [GitHub Releases](https://github.com/mitiok2002/clipper/releases/latest):

| Platform | Artifact | Link |
| :--- | :--- | :--- |
| **macOS (Apple Silicon)** | `Clipper_x.x.x_aarch64.dmg` | [Latest Release](https://github.com/mitiok2002/clipper/releases/latest) |
| **macOS (Intel)** | `Clipper_x.x.x_x64.dmg` | [Latest Release](https://github.com/mitiok2002/clipper/releases/latest) |
| **Windows (x64)** | `Clipper_x.x.x_x64-setup.exe` / `Clipper_x.x.x_x64_en-US.msi` | [Latest Release](https://github.com/mitiok2002/clipper/releases/latest) |
| **Android (ARM64)** | `Clipper_x.x.x_android-arm64.apk` | [Latest Release](https://github.com/mitiok2002/clipper/releases/latest) |

### Features

- **Local Wi-Fi real-time sync:** Synchronize copied text and images (up to **12 MB**, with configurable compression presets) directly between paired devices connected to the **same local Wi-Fi network** — no cloud servers or internet required.
- **Two-way screenshot & image sync:** New Android screenshots automatically sync to paired **macOS** and **Windows** devices (`Clipboard` for instant `⌘V` / `Ctrl+V`, `As file`, or `Clipboard & file`) — and screenshots copied to the clipboard on macOS or Windows sync right back to Android and other paired devices.
- **Encrypted chunked file transfers & Drop Island:** Send files strictly to online paired devices (with a multi-device recipient picker when 2+ peers are online), live progress tracking, cancel support, and native OS folder pickers, plus a compact pure-black **File Drop Island** on macOS/Windows (auto-appears on macOS when dragging files, 3 screen edges, vertical progress on side shelves, and a 1-click completion capsule with **In Finder** / **In Folder** and **Open**), **Android 16+ Live Updates** status-bar capsules with ETA, and actionable file-saved notifications (**Open** / **Downloads**).
- **24-hour offline history buffer:** When paired devices have no direct Wi-Fi connection (for example, when you step out with your phone or a computer is asleep), Clipper queues up to **20** recent copies for 24 hours and delivers them automatically once back on the same Wi-Fi network (items older than 5 minutes are added to **History** without overwriting your active OS clipboard).
- **Desktop tray & global shortcut:** Lives cleanly in the **macOS Menu Bar** (without a Dock icon) and the **Windows System Tray**, offering `Send File…`, `Open Downloads Folder`, device status, a 5-item `Recent` submenu, `Settings…`, `Quit`, and a configurable global shortcut (`⌘⇧D` on macOS / `Ctrl+Shift+D` on Windows).
- **Windows desktop support:** Full clipboard image sync, native Windows file and folder dialogs, system tray transfer progress tooltip, and **Windows Hello** unlock.
- **Themes & localization:** Switch between **Light**, **Dark**, and **System** themes and **English** / **Russian** (`EN` / `RU`) UI languages.
- **Screen lock without vault reset:** Protect the app with a **PIN**, **Touch ID** (macOS), **Biometrics** (Android), or **Windows Hello** (Windows) without resetting your encrypted vault, plus optional password-manager secret skipping.
- **History image previews & encrypted disk cache:** Inline `56×56` thumbnails with click-to-preview lightbox modal, plus an optional **Save images in history** toggle to keep full-resolution images encrypted on disk within your history limit.
- **In-app updates:** Automatic update checks and in-app installation on **macOS**, **Windows** (signed Tauri updater), and **Android** (SHA-256 verified 1-tap APK installer) without leaving the app.

### Quick Install & First Setup

#### 1. macOS

1. Download `Clipper_x.x.x_aarch64.dmg` (Apple Silicon) or `Clipper_x.x.x_x64.dmg` (Intel) and drag **Clipper.app** into **Applications**.
2. Because local/community builds are unsigned, macOS Gatekeeper may block the first launch:
   - Open **System Settings → Privacy & Security** and click **Open Anyway**, **or** run in Terminal:
     ```bash
     xattr -cr /Applications/Clipper.app
     ```
3. Launch **Clipper**, enter a device name visible to your other devices, and finish onboarding.
4. The Clipper icon appears in the top-right **Menu Bar**. Optionally enable **Launch at login** under **Settings → System**.

> App data and the encrypted vault on macOS are stored at:
> `~/Library/Application Support/io.github.mitiok2002.clipper`

#### 2. Windows

1. Download `Clipper_x.x.x_x64-setup.exe` (or `Clipper_x.x.x_x64_en-US.msi`) and run the installer.
2. If **Windows SmartScreen** displays an unrecognized app prompt, click **More info → Run anyway**.
3. Launch **Clipper** and enter a device name. Clipper lives in the system tray with the quick menu, live transfer progress tooltips, optional **Launch at login** (**Settings → System**), and **Windows Hello** screen lock.

> App data and the encrypted vault on Windows are stored at:
> `%APPDATA%\io.github.mitiok2002.clipper`

> **Tip — Avoid conflicting clipboard sync tools:** If copied screenshots appear in Clipper's history but immediately stop pasting via `Ctrl+V` (getting overwritten with a blank space), disable duplicate phone↔PC clipboard syncing in other apps such as **Windows Phone Link** (*Settings → Features → Cross-device copy and paste*), **HONOR PC Manager / MagicRing**, **Huawei Share**, **Samsung Flow**, **KDE Connect**, or **Windows Cloud Clipboard / SwiftKey**.

#### 3. Android

> Because the Android build is sideloaded from an `.apk`, Android requires confirming installation and enabling the Accessibility Service for background clipboard monitoring.

1. Download `Clipper_x.x.x_android-arm64.apk` and open it on your phone.
2. If **Google Play Protect** shows an unrecognized developer warning, tap **More details → Install anyway**.
3. Open **Clipper** and set a device name.
4. **Enable Accessibility Service** (required on Android 10+ to read copied text in the background):
   1. On the Clipper Home banner, tap **Open Accessibility**.
   2. Find **Clipper** under downloaded services and attempt to toggle it on once — Android will block it and show a restricted-settings warning (this is expected). Tap **OK** and return to Clipper.
   3. On the same banner, tap **App Info**:
      - **Stock Android / Pixel / Samsung:** tap the **⋮** menu in the top-right corner of App Info → **Allow restricted settings**.
      - **OnePlus (OxygenOS) / Realme / OPPO:** scroll to the bottom of App Info and enable **Allow restricted settings** (the toggle only appears after attempting step 2).
   4. Tap **Open Accessibility** again and enable **Clipper**. You can also check its status anytime under **Settings → System → Accessibility Service**.
5. **Recommended for reliable background sync:** open **App Info → Battery** and select **Unrestricted**, and allow autostart if your OEM restricts background apps.

#### 4. Pairing Devices

1. Make sure your devices are on the **same local Wi-Fi network** (with client/AP isolation disabled).
2. Keep Clipper open on both devices and go to **Devices → Discovered Devices**.
3. Tap **Pair** next to the target device.
4. Verify the 6-digit code in **Confirm PIN** matches on both screens and confirm pairing.

Once paired, clipboard text, images, screenshots, and files sync directly over your LAN.

### Private by Default

- **LAN-only discovery & transport:** Devices discover each other locally via **mDNS** and communicate directly over **TCP port `31773`** using **libp2p** — traffic never leaves your Wi-Fi network.
- **Per-device end-to-end encryption:** Every pairing establishes keys via **X25519** and encrypts payloads with **AES-256-GCM** individually per paired peer (never reusing a single ciphertext across devices).
- **Zero telemetry, zero accounts:** No sign-ups, no cloud relays, no analytics, and no tracking.
- Read more in [SECURITY.md](SECURITY.md) and [ARCHITECTURE.md](ARCHITECTURE.md).

### Origin & Attribution

**Clipper** is an active fork of **[DecentPaste](https://github.com/decentpaste/decentpaste)** (branched from **v0.8.1**).

Many thanks to the original DecentPaste authors and contributors for designing and building the **Tauri v2**, **libp2p**, and encrypted vault foundation that makes local-first P2P clipboard sharing possible. Building on top of DecentPaste v0.8.1, Clipper extends the experience with a desktop Menu Bar / System Tray workflow, two-way automatic screenshot and compressed clipboard image sync (up to 12 MB), encrypted chunked file transfers with live progress & cancel, Windows desktop clipboard image & native dialog support, Light/Dark/System themes, English/Russian localization, screen lock with Touch ID / Biometrics / Windows Hello without vault reset, and a 24-hour offline history buffer.

> Derived from the [DecentPaste](https://github.com/decentpaste/decentpaste) source code. DecentPaste™ is a trademark of the DecentPaste project. Clipper is an independent fork and is not officially endorsed by DecentPaste.

### Build, Release & Promo Scripts

Prerequisites: Node.js + Yarn, Rust toolchain, Xcode Command Line Tools (macOS), Visual Studio Build Tools (Windows), and Android SDK / NDK (Android).

```bash
git clone https://github.com/mitiok2002/clipper.git
cd clipper/clipper-app
yarn install

# Development mode (desktop)
yarn tauri dev

# Frontend type-check & production bundle (TypeScript + Vite)
yarn build

# Rust backend unit tests
cd src-tauri && cargo test

# Desktop release bundle (macOS .app + .dmg / Windows installer)
yarn tauri build

# Android release APK (ARM64)
yarn tauri android build --apk --target aarch64
```

Repository automation scripts (run from the repo root):

```bash
# Bump version, update manifests, and tag a release
./scripts/release.sh <version>

# Regenerate README promo GIF and feature cards
node scripts/render-promo.mjs
```

### License

Licensed under the **Apache License 2.0** — see [LICENSE](LICENSE) and [NOTICE](NOTICE) for full copyright and third-party attribution details.

---

## Русский

> Проект изначально делался для себя — чтобы решить задачу бесшовной синхронизации буфера обмена между **Android**, **macOS** и **Windows**.
>
> В реальном времени устройства синхронизируются в **одной локальной Wi-Fi сети**, но находиться в ней одновременно не обязательно: если второе устройство было офлайн или в другой сети, скопированные записи хранятся **24 часа** и автоматически «долетают» при возвращении в общую Wi-Fi сеть. Попутно решилась и задача быстрой передачи файлов между устройствами. Никакого хранения данных в облаках — только прямая зашифрованная передача с устройства на устройство.

### Скачать

Актуальные установщики и пакеты доступны в [GitHub Releases](https://github.com/mitiok2002/clipper/releases/latest):

| Платформа | Файл | Ссылка |
| :--- | :--- | :--- |
| **macOS (Apple Silicon)** | `Clipper_x.x.x_aarch64.dmg` | [Последний релиз](https://github.com/mitiok2002/clipper/releases/latest) |
| **macOS (Intel)** | `Clipper_x.x.x_x64.dmg` | [Последний релиз](https://github.com/mitiok2002/clipper/releases/latest) |
| **Windows (x64)** | `Clipper_x.x.x_x64-setup.exe` / `Clipper_x.x.x_x64_en-US.msi` | [Последний релиз](https://github.com/mitiok2002/clipper/releases/latest) |
| **Android (ARM64)** | `Clipper_x.x.x_android-arm64.apk` | [Последний релиз](https://github.com/mitiok2002/clipper/releases/latest) |

### Основные возможности

- **Синхронизация в реальном времени по локальной Wi-Fi сети:** мгновенная передача скопированного текста и изображений (до **12 МБ**, с настраиваемым сжатием) напрямую между связанными устройствами, когда они находятся в **одной локальной Wi-Fi сети** — без облачных серверов и интернета.
- **Двусторонняя синхронизация скриншотов и изображений:** новые скриншоты с Android автоматически отправляются на связанные устройства **macOS** и **Windows** (`В буфер` для мгновенного `⌘V` / `Ctrl+V`, `Как файл` или `В буфер и файлом`), а скриншоты, скопированные в буфер обмена на компьютере, так же мгновенно прилетают на Android и другие устройства.
- **Зашифрованная передача файлов чанками и островок сброса:** отправка файлов только подключённым сейчас устройствам (с выбором получателей чекбоксами, если в сети 2+ устройства), отображение прогресса в реальном времени, кнопка отмены и системный выбор папки загрузки, плюс компактный чёрный **островок для файлов** на macOS и Windows (на macOS появляется сам при перетаскивании файлов, 3 края экрана, вертикальный прогресс на боковых полках и капсула завершения с кнопками **«В Finder»** / **«В папке»** и **«Открыть»**), поддержка **Android 16+ Live Updates** у фронтальной камеры с расчётом ETA и уведомления по сохранении файла с кнопками **«Открыть»** и **«Загрузки»**.
- **Офлайн-буфер истории на 24 часа:** если между устройствами временно нет прямой Wi-Fi связи (например, вы вышли с телефоном из дома или компьютер был выключен), Clipper сохраняет до **20** последних записей на 24 часа и автоматически доставляет их после возвращения в общую Wi-Fi сеть (записи старше 5 минут попадают в **Историю**, не перезаписывая текущий буфер обмена).
- **Системный трей и горячая клавиша на компьютере:** приложение работает в **Menu Bar на macOS** (без иконки в Dock) и в **системном трее Windows** с быстрым меню (`Отправить файл…`, `Открыть папку загрузки`, статус устройств, подменю `Недавнее` на 5 записей, `Настройки…`, `Выход`) и настраиваемой глобальной клавишей (`⌘⇧D` на macOS / `Ctrl+Shift+D` на Windows).
- **Поддержка Windows:** синхронизация изображений в буфере обмена, системные диалоги выбора файлов и папок, подсказка прогресса передачи в системном трее и разблокировка через **Windows Hello**.
- **Темы и языки интерфейса:** **Светлая**, **Тёмная** и **Системная** темы, а также полная локализация на **русский** и **английский** языки (`RU` / `EN`).
- **Блокировка экрана без сброса хранилища:** защита приложения **PIN-кодом**, **Touch ID** (macOS), **биометрией** (Android) или **Windows Hello** (Windows) без пересоздания зашифрованного хранилища, плюс пропуск секретов из менеджеров паролей.
- **Превью и шифрованное хранение изображений в истории:** миниатюры `56×56` с просмотром в полном размере по клику и опциональный переключатель **«Сохранять изображения в истории»** для шифрованного хранения оригиналов на диске в пределах лимита истории.
- **Обновление внутри приложения:** автоматическая проверка и установка новых версий прямо в приложении на **macOS**, **Windows** (подписанный Tauri updater) и **Android** (установка APK в 1 тап с проверкой SHA-256).

### Быстрая установка и первая настройка

#### 1. macOS

1. Скачайте `Clipper_x.x.x_aarch64.dmg` (Apple Silicon) или `Clipper_x.x.x_x64.dmg` (Intel) и перетащите **Clipper.app** в папку **Программы (Applications)**.
2. При первом запуске неподписанной сборки macOS Gatekeeper может заблокировать приложение:
   - Откройте **Системные настройки → Конфиденциальность и безопасность** и нажмите **«Всё равно открыть»**, **или** выполните в Терминале:
     ```bash
     xattr -cr /Applications/Clipper.app
     ```
3. Запустите **Clipper**, задайте имя устройства и завершите начальную настройку.
4. Иконка Clipper появится в строке меню (**Menu Bar**) справа вверху. При желании включите **«Запускать при входе»** в **Настройки → Система**.

> Данные и зашифрованное хранилище на macOS хранятся в:
> `~/Library/Application Support/io.github.mitiok2002.clipper`

#### 2. Windows

1. Скачайте `Clipper_x.x.x_x64-setup.exe` (или `Clipper_x.x.x_x64_en-US.msi`) и запустите установщик.
2. Если **Windows SmartScreen** покажет предупреждение о неизвестном издателе, нажмите **Подробнее → Выполнить в любом случае**.
3. Запустите **Clipper** и укажите имя устройства. Приложение работает в системном трее с быстрым меню, отображением прогресса передачи, опциональным автозапуском **«Запускать при входе»** (**Настройки → Система**) и поддержкой **Windows Hello**.

> Данные и зашифрованное хранилище на Windows хранятся в:
> `%APPDATA%\io.github.mitiok2002.clipper`

> **Совет — конфликт с другими синхронизаторами буфера:** если скриншоты появляются в истории Clipper, но сразу перестают вставляться по `Ctrl+V` (перетираются пробелом), отключите дублирующую синхронизацию буфера между телефоном и ПК в других программах: **Windows «Связь с телефоном» (Phone Link)** (*Настройки → Функции → Копирование и вставка между устройствами*), **HONOR PC Manager / MagicRing**, **Huawei Share**, **Samsung Flow**, **KDE Connect** или облачной синхронизации **Windows / SwiftKey**.

#### 3. Android

> На Android приложение устанавливается вручную из `.apk` (sideload), поэтому система попросит подтвердить установку и разрешить работу сервиса Спецвозможностей для фонового чтения буфера.

1. Скачайте `Clipper_x.x.x_android-arm64.apk` и откройте файл на смартфоне.
2. Если **Google Play Защита** покажет предупреждение о неизвестном разработчике, нажмите **Подробнее → Всё равно установить**.
3. Откройте **Clipper** и введите имя устройства.
4. **Включите Спецвозможности (Accessibility Service)** — без этого Android 10+ не даёт читать буфер обмена в фоне:
   1. На главном экране Clipper в баннере нажмите **«Открыть спецвозможности»**.
   2. Найдите **Clipper** в списке скачанных сервисов и **попробуйте один раз включить переключатель** — Android заблокирует настройку и покажет предупреждение об ограниченном доступе (так и должно быть). Нажмите **ОК** и вернитесь в Clipper.
   3. В том же баннере Clipper нажмите **«О приложении»**:
      - **Чистый Android / Pixel / Samsung:** нажмите меню **⋮** в правом верхнем углу экрана «О приложении» → **«Разрешить настройки с ограниченным доступом»**.
      - **OnePlus (OxygenOS) / Realme / OPPO:** пролистайте экран «О приложении» в самый низ и включите тумблер **«Разрешить настройки с ограниченным доступом»** (пункт появляется только после попытки из шага 2).
   4. Снова нажмите **«Открыть спецвозможности»** и включите сервис **Clipper**. Статус сервиса также всегда виден в **Настройки → Система → Спецвозможности**.
5. **Рекомендуется для стабильной фоновой синхронизации:** откройте **«О приложении» → Батарея** и выберите **«Не ограничивать»**, а также разрешите автозапуск, если прошивка ограничивает фоновые приложения.

#### 4. Сопряжение устройств

1. Убедитесь, что устройства находятся в **одной локальной Wi-Fi сети** (и на роутере отключена изоляция клиентов / AP Isolation).
2. Держите Clipper открытым на обоих устройствах и перейдите во вкладку **Устройства → Найденные устройства**.
3. Нажмите **«Связать»** рядом с нужным устройством.
4. Сверьте 6-значный код в окне **«Подтвердите PIN»** на обоих экранах и подтвердите **Сопряжение**.

После сопряжения текст, изображения, скриншоты и файлы начнут передаваться напрямую по локальной сети.

### Приватность и безопасность

- **Только локальная сеть (LAN):** поиск устройств работает через **mDNS**, а передача данных — напрямую по **TCP-порту `31773`** на базе **libp2p**, без облачных серверов и внешних релеев.
- **Сквозное шифрование для каждого устройства:** при сопряжении выполняется обмен ключами по **X25519**, а все данные шифруются **AES-256-GCM** индивидуально для каждого связанного устройства (шифротекст никогда не переиспользуется между разными пирами).
- **Ноль телеметрии и аккаунтов:** без регистрации, аналитики и сбора персональных данных.
- Подробности — в документах [SECURITY.md](SECURITY.md) и [ARCHITECTURE.md](ARCHITECTURE.md).

### Происхождение проекта и благодарность DecentPaste

**Clipper** — активный форк проекта **[DecentPaste](https://github.com/decentpaste/decentpaste)** (ответвление от версии **v0.8.1**).

Мы искренне благодарны авторам и контрибьюторам оригинального **DecentPaste** за продуманную архитектуру на **Tauri v2**, **libp2p** и зашифрованном локальном хранилище. Развивая эту основу, Clipper добавляет работу из Menu Bar на macOS и трея на Windows, двустороннюю автоматическую синхронизацию скриншотов и сжатых изображений до 12 МБ, шифрованную передачу файлов чанками с прогрессом и отменой, нативную поддержку изображений и диалогов в Windows, светлую/тёмную темы, русскую и английскую локализации, блокировку экрана через Touch ID / биометрию / Windows Hello без сброса хранилища, а также 24-часовой офлайн-буфер истории.

> Производный проект на базе исходного кода [DecentPaste](https://github.com/decentpaste/decentpaste). DecentPaste™ является товарным знаком проекта DecentPaste. Clipper является независимым форком и не имеет официального одобрения со стороны DecentPaste.

### Сборка из исходников и скрипты

Требования: Node.js + Yarn, Rust toolchain, Xcode Command Line Tools (для macOS), Visual Studio Build Tools (для Windows), Android SDK / NDK (для Android).

```bash
git clone https://github.com/mitiok2002/clipper.git
cd clipper/clipper-app
yarn install

# Режим разработки (desktop)
yarn tauri dev

# Проверка типов и сборка фронтенда (TypeScript + Vite)
yarn build

# Юнит-тесты Rust-бэкенда
cd src-tauri && cargo test

# Релизная сборка для desktop (macOS .app + .dmg / установщик Windows)
yarn tauri build

# Релизная сборка APK для Android (ARM64)
yarn tauri android build --apk --target aarch64
```

Скрипты автоматизации в корне репозитория:

```bash
# Обновление версии, манифестов и создание релизного тега
./scripts/release.sh <version>

# Перегенерация промо-GIF и карточек возможностей для README
node scripts/render-promo.mjs
```

### Лицензия

Проект распространяется под лицензией **Apache License 2.0** — подробности об авторских правах и сторонних зависимостях см. в [LICENSE](LICENSE) и [NOTICE](NOTICE).
