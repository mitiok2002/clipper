<p align="center"><img src="docs/assets/readme/logo.png" width="96" alt="Clipper logo"></p>

<h1 align="center">Clipper</h1>

<p align="center">
  Cross-platform P2P clipboard, screenshot, and file sharing for <strong>macOS</strong>, <strong>Windows</strong>, and <strong>Android</strong>.<br>
  Direct P2P over LAN &amp; Internet (QUIC) — no cloud storage, no accounts.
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
> Devices sync in real time both on the **same local Wi-Fi (LAN)** and **over the internet** (direct P2P hole-punching or encrypted QUIC relay — works even over mobile LTE), with an optional **Local network only** toggle in Settings. Devices don't need to be online at the same time: if a paired device is offline or asleep, recent copies stay queued for **24 hours** and arrive automatically once it reconnects. Along the way, it also solved fast encrypted file transfers between devices. No cloud storage, no accounts — strictly end-to-end encrypted device-to-device transfer.

### Download

Grab the latest installers and packages from [GitHub Releases](https://github.com/mitiok2002/clipper/releases/latest):

| Platform | Artifact | Link |
| :--- | :--- | :--- |
| **macOS (Apple Silicon)** | `Clipper_x.x.x_aarch64.dmg` | [Latest Release](https://github.com/mitiok2002/clipper/releases/latest) |
| **macOS (Intel)** | `Clipper_x.x.x_x64.dmg` | [Latest Release](https://github.com/mitiok2002/clipper/releases/latest) |
| **Windows (x64)** | `Clipper_x.x.x_x64-setup.exe` / `Clipper_x.x.x_x64_en-US.msi` | [Latest Release](https://github.com/mitiok2002/clipper/releases/latest) |
| **Android (ARM64)** | `Clipper_x.x.x_android-arm64.apk` | [Latest Release](https://github.com/mitiok2002/clipper/releases/latest) |

### Features

- **Real-time P2P sync over LAN & Internet:** Synchronize copied text and images (up to **12 MB**, with configurable compression presets) directly over **local Wi-Fi (LAN)** and across **different networks / mobile LTE** via direct P2P hole-punching or encrypted QUIC relay. Paired devices display live `LAN`, `P2P`, or `Relay` badges, and an optional **Local network only** toggle in **Settings → Network** keeps all traffic strictly on Wi-Fi.
- **Redesigned Devices tab & Internet Invite Codes:** Unified **`+ Add`** sheet supports both automatic **mDNS** nearby pairing (with 6-digit PIN verification and Android heads-up pairing notifications) and one-time **`CLP1-...` invite codes** (valid for 15 minutes) for pairing devices across different networks.
- **Two-way screenshot & image sync:** New Android screenshots automatically sync to paired **macOS** and **Windows** devices (`Clipboard` for instant `⌘V` / `Ctrl+V`, `As file`, or `Clipboard & file`) — and screenshots copied to the clipboard on macOS or Windows sync right back to Android and other paired devices.
- **Encrypted chunked file transfers & Drop Island:** Send files strictly to online paired devices (with a multi-device recipient picker when 2+ peers are online), live progress tracking, cancel support, and native OS folder pickers, plus a compact pure-black **File Drop Island** on macOS/Windows (auto-appears on macOS when dragging files, 3 screen edges, vertical progress on side shelves, and a 1-click completion capsule with **In Finder** / **In Folder** and **Open**), **Android 16+ Live Updates** status-bar capsules with ETA, and actionable file-saved notifications (**Open** / **Downloads**).
- **24-hour offline history buffer:** When paired devices are temporarily offline (for example, when you step out with your phone or a computer is asleep), Clipper queues up to **20** recent copies for 24 hours and delivers them automatically once the peer comes back online (Wi-Fi or mobile internet; items older than 5 minutes are added to **History** without overwriting your active OS clipboard).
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

Open **Devices → + Add** on both devices and pick the flow that fits your network:

1. **Same Wi-Fi (LAN):** The nearby device appears automatically via **mDNS**. Tap **Pair**, then verify the matching 6-digit PIN on both screens and confirm (on Android, incoming pairing requests also show a heads-up notification if the app is in the background).
2. **Different networks (Internet):** On one device tap **+ Add → Create code** to generate a one-time `CLP1-...` invite code valid for **15 minutes**, then enter that code on the second device to pair.

Once paired, clipboard text, images, screenshots, and files sync securely over LAN or the internet (with live `LAN`, `P2P`, or `Relay` status badges).

### Private by Default

- **`iroh` (QUIC + TLS 1.3) transport:** Local discovery via **mDNS** and direct LAN connections on home Wi-Fi; across different networks, Clipper uses direct P2P hole-punching with an encrypted QUIC relay fallback (the relay only forwards opaque encrypted packets and stores nothing).
- **Optional Local network only mode:** Toggle **Local network only** in **Settings → Network** to disable relays and external discovery completely so traffic never leaves your Wi-Fi.
- **Double E2E encryption:** On top of QUIC/TLS 1.3, every pairing derives keys via **X25519** and encrypts clipboard payloads & files with **AES-256-GCM** individually per paired peer (never reusing ciphertext across devices).
- **Zero telemetry, zero cloud storage, zero accounts:** No sign-ups, no analytics, and no tracking.
- Read more in [SECURITY.md](SECURITY.md) and [ARCHITECTURE.md](ARCHITECTURE.md).

### Origin & Attribution

**Clipper** is an active fork of **[DecentPaste](https://github.com/decentpaste/decentpaste)** (branched from **v0.8.1**).

Many thanks to the original DecentPaste authors and contributors for designing and building the **Tauri v2** and encrypted vault foundation that makes local-first P2P clipboard sharing possible. Building on top of DecentPaste v0.8.1, Clipper evolved its networking layer from libp2p to **`iroh` (QUIC)** for seamless LAN and internet P2P sync, and extends the experience with a desktop Menu Bar / System Tray workflow, two-way automatic screenshot and compressed clipboard image sync (up to 12 MB), encrypted chunked file transfers with live progress & cancel, Windows desktop clipboard image & native dialog support, Light/Dark/System themes, English/Russian localization, screen lock with Touch ID / Biometrics / Windows Hello without vault reset, and a 24-hour offline history buffer.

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
> Устройства синхронизируются в реальном времени и в **одной локальной Wi-Fi сети**, и **через интернет** (прямой P2P или зашифрованный QUIC-релей — работает даже через мобильный LTE), а при желании в настройках можно включить строгий режим **«Только локальная сеть»**. Находиться онлайн одновременно не обязательно: если второе устройство было выключено или без сети, последние записи хранятся **24 часа** и автоматически «долетают» при подключении. Попутно решилась и задача быстрой передачи файлов между устройствами. Никакого хранения данных в облаках и никаких аккаунтов — только сквозная зашифрованная передача с устройства на устройство.

### Скачать

Актуальные установщики и пакеты доступны в [GitHub Releases](https://github.com/mitiok2002/clipper/releases/latest):

| Платформа | Файл | Ссылка |
| :--- | :--- | :--- |
| **macOS (Apple Silicon)** | `Clipper_x.x.x_aarch64.dmg` | [Последний релиз](https://github.com/mitiok2002/clipper/releases/latest) |
| **macOS (Intel)** | `Clipper_x.x.x_x64.dmg` | [Последний релиз](https://github.com/mitiok2002/clipper/releases/latest) |
| **Windows (x64)** | `Clipper_x.x.x_x64-setup.exe` / `Clipper_x.x.x_x64_en-US.msi` | [Последний релиз](https://github.com/mitiok2002/clipper/releases/latest) |
| **Android (ARM64)** | `Clipper_x.x.x_android-arm64.apk` | [Последний релиз](https://github.com/mitiok2002/clipper/releases/latest) |

### Основные возможности

- **Синхронизация в реальном времени по LAN и через интернет:** мгновенная передача скопированного текста и изображений (до **12 МБ**, с настраиваемым сжатием) напрямую в **локальной Wi-Fi сети** и через **интернет / мобильный LTE** (прямой P2P hole-punching или зашифрованный QUIC-релей). Карточки устройств показывают живые бейджи `LAN`, `P2P` или `Relay`, а в **Настройки → Сеть** можно включить строгий режим **«Только локальная сеть»**.
- **Обновлённая вкладка «Устройства» и коды приглашения:** единое меню **`+ Добавить`** объединяет автоматический поиск устройств рядом по **mDNS** (с подтверждением 6-значного PIN и всплывающими уведомлениями на Android) и одноразовые **коды приглашения `CLP1-...`** (действуют 15 минут) для сопряжения устройств в разных сетях.
- **Двусторонняя синхронизация скриншотов и изображений:** новые скриншоты с Android автоматически отправляются на связанные устройства **macOS** и **Windows** (`В буфер` для мгновенного `⌘V` / `Ctrl+V`, `Как файл` или `В буфер и файлом`), а скриншоты, скопированные в буфер обмена на компьютере, так же мгновенно прилетают на Android и другие устройства.
- **Зашифрованная передача файлов чанками и островок сброса:** отправка файлов только подключённым сейчас устройствам (с выбором получателей чекбоксами, если в сети 2+ устройства), отображение прогресса в реальном времени, кнопка отмены и системный выбор папки загрузки, плюс компактный чёрный **островок для файлов** на macOS и Windows (на macOS появляется сам при перетаскивании файлов, 3 края экрана, вертикальный прогресс на боковых полках и капсула завершения с кнопками **«В Finder»** / **«В папке»** и **«Открыть»**), поддержка **Android 16+ Live Updates** у фронтальной камеры с расчётом ETA и уведомления по сохранении файла с кнопками **«Открыть»** и **«Загрузки»**.
- **Офлайн-буфер истории на 24 часа:** если связанное устройство временно без сети (например, телефон был выключен или компьютер уснул), Clipper сохраняет до **20** последних записей на 24 часа и автоматически доставляет их, как только устройство снова выйдет в сеть (Wi-Fi или мобильный интернет; записи старше 5 минут попадают в **Историю**, не перезаписывая текущий буфер обмена).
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

Откройте **Устройства → + Добавить** на обоих устройствах и выберите подходящий способ:

1. **В одной Wi-Fi сети (LAN):** устройство рядом появится автоматически через **mDNS**. Нажмите **«Связать»**, сверьте 6-значный PIN на обоих экранах и подтвердите сопряжение (если на Android приложение свёрнуто, придёт всплывающее уведомление о запросе).
2. **В разных сетях (через интернет):** на одном устройстве нажмите **+ Добавить → Создать код**, чтобы получить одноразовый код приглашения `CLP1-...` (действует **15 минут**), и введите его на втором устройстве.

После сопряжения текст, изображения, скриншоты и файлы будут синхронизироваться по локальной сети или через интернет (с живыми бейджами `LAN`, `P2P` или `Relay`).

### Приватность и безопасность

- **Транспорт `iroh` (QUIC + TLS 1.3):** локальный поиск через **mDNS** и прямые LAN-соединения в домашнем Wi-Fi; между разными сетями используется прямой P2P hole-punching с резервным переходом на зашифрованный QUIC-релей (релей только пересылает непрозрачные зашифрованные пакеты и ничего не хранит).
- **Опциональный режим «Только локальная сеть»:** переключатель в **Настройки → Сеть** полностью отключает релеи и внешнее обнаружение — трафик не покидает ваш Wi-Fi.
- **Двойное сквозное шифрование:** поверх QUIC/TLS 1.3 при сопряжении выполняется обмен ключами по **X25519**, а буфер обмена и файлы шифруются **AES-256-GCM** индивидуально для каждого связанного устройства (шифротекст никогда не переиспользуется между разными пирами).
- **Ноль телеметрии, облачного хранения и аккаунтов:** без регистрации, аналитики и сбора персональных данных.
- Подробности — в документах [SECURITY.md](SECURITY.md) и [ARCHITECTURE.md](ARCHITECTURE.md).

### Происхождение проекта и благодарность DecentPaste

**Clipper** — активный форк проекта **[DecentPaste](https://github.com/decentpaste/decentpaste)** (ответвление от версии **v0.8.1**).

Мы искренне благодарны авторам и контрибьюторам оригинального **DecentPaste** за продуманную архитектуру на **Tauri v2** и зашифрованном локальном хранилище. Развивая эту основу, Clipper перевёл сетевой слой с libp2p на **`iroh` (QUIC)** для бесшовной синхронизации по LAN и через интернет, а также добавляет работу из Menu Bar на macOS и трея на Windows, двустороннюю автоматическую синхронизацию скриншотов и сжатых изображений до 12 МБ, шифрованную передачу файлов чанками с прогрессом и отменой, нативную поддержку изображений и диалогов в Windows, светлую/тёмную темы, русскую и английскую локализации, блокировку экрана через Touch ID / биометрию / Windows Hello без сброса хранилища и 24-часовой офлайн-буфер истории.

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
