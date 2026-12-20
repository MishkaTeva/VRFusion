# VRFusion 🥽

[![Release](https://img.shields.io/github/v/release/MishkaTeva/VRFusion?color=00e676&label=Release&logo=github)](https://github.com/MishkaTeva/VRFusion/releases/latest)
[![SteamVR](https://img.shields.io/badge/SteamVR-2.x%20Ready-0070BA?logo=steam)](https://store.steampowered.com/app/250820/SteamVR/)
[![Display](https://img.shields.io/badge/Display-120%20FPS%20AMOLED-76B900?logo=nvidia)](https://github.com/MishkaTeva/VRFusion)
[![Tracking](https://img.shields.io/badge/FBT-Xbox%20360%20Kinect-107C41?logo=xbox)](https://github.com/MishkaTeva/VRFusion)
[![Client](https://img.shields.io/badge/Client-Android%20APK-3DDC84?logo=android)](https://github.com/MishkaTeva/VRFusion/releases/latest)
[![Driver](https://img.shields.io/badge/Driver-C%2B%2B17%20OpenVR-00599C?logo=c%2B%2B)](https://github.com/MishkaTeva/VRFusion)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
[![CI](https://github.com/MishkaTeva/VRFusion/actions/workflows/ci.yml/badge.svg)](https://github.com/MishkaTeva/VRFusion/actions)

**High-performance DIY SteamVR System: 120 FPS NVENC Stereo Streaming, Android HMD, Xbox 360 Kinect Full Body Tracking (FBT) & Unified Control Center.**

*Единая высокопроизводительная VR-система 120 FPS на базе смартфона (Samsung Galaxy S21 FE), нативного драйвера SteamVR и трекинга тела через Xbox 360 Kinect.*

---

## 🇬🇧 English Quick Start & Features

- **Hardware:** Any modern Android phone (AMOLED 90/120Hz, MediaCodec H.264/HEVC), NVIDIA GPU (NVENC), optional Xbox 360 Kinect for Full Body Tracking (8 trackers) + XInput gamepad for VR controllers.
- **Language:** Auto-detects Windows/Android OS locale (`EN` / `RU`) with instant **`🌐 EN | RU`** toggle in the Control Center header.
- **Key Features:**
  - **Direct SteamVR Virtual Display** (`1920x1080` stereo @ up to 120 FPS via Named Pipe -> NVENC `H.264`/`HEVC` -> phone `MediaCodec` over USB or Wi-Fi).
  - **6DoF / Sensor Fusion:** Phone `GAME_ROTATION_VECTOR` + real `TYPE_GYROSCOPE` prediction, Neck-Pivot rotation model, automatic Yaw-drift compensation, and 180° back-facing Kinect auto-flip.
  - **30→120 Hz Interpolation & Haptics:** Smooth pose interpolation for controllers & FBT trackers + real SteamVR haptic vibration forwarded to XInput gamepad.
  - **Rust VR Safety Overlay:** Real-time 3D depth room radar & holographic floor grid inside SteamVR.
- **1-Click Launch:**
  1. Install [`VRFusion.apk`](https://github.com/MishkaTeva/VRFusion/releases/latest) on your Android phone (enable USB or Wireless Debugging).
  2. Copy `driver_vrfusion` to `<SteamVR>\drivers\vrfusion` (or run `build_driver.bat`).
  3. Launch `vrfusion_ui/target/release/vrfusion_ui.exe` and click **`▶ Start VR`**.
  4. Press **Volume +/-** on the phone to recenter your view.
  5. USB carries video and TCP control. Keep the phone on the same network as the PC for UDP head tracking.

---

## 📥 Загрузка (Quick Download)

Готовый клиент для Android доступен в разделе релизов:
* **[Скачать VRFusion.apk (v2.1.0)](https://github.com/MishkaTeva/VRFusion/releases/latest)**

---

## 🌟 Основные возможности

* **⚡ Прямой стерео-стриминг до 120 FPS (H.264 / HEVC NVENC):**
  Захват кадров напрямую из виртуального дисплея композитора SteamVR через именованный пайп (`\\.\pipe\vrfusion_stream`). Аппаратное кодирование через NVIDIA NVENC (`h264_nvenc` / `hevc_nvenc`, профиль `ull`, настраиваемый битрейт `10–150 Мбит/с` или режим без лимита `CQP 18`) с передачей по USB (ADB) или Wi-Fi (порт 6004).
* **📶 Двойной режим связи (USB + Wi-Fi):**
  Видео и управляющий TCP-канал работают через USB (ADB) или общую сеть Wi-Fi. Трекинг головы (UDP) требует сетевого соединения с ПК даже при видео по USB.
* **🎯 Full Body Tracking (FBT) на базе Xbox 360 Kinect:**
  Нативная C++ интеграция с Microsoft Kinect SDK 1.8 прямо внутри драйвера SteamVR: 8 виртуальных устройств (таз, грудь, колени, стопы, локти) и док-станция Kinect в VR.
* **🛡️ Rust VR Оверлей (`vrfusion_overlay`):**
  Радар препятствий в VR, сетка пола и окно камеры Kinect (Passthrough) прямо в мире SteamVR (`\\.\pipe\vrfusion_kinect_cam`, порт 9557).
* **🎮 Эмуляция и ремаппер контроллеров (XInput → Valve Index Knuckles):**
  Полноценный визуальный ремаппер в Control Center: назначение любых физических кнопок, нажатия на стик и каждой отдельной оси стиков/курков (`LS-X/Y`, `RS-X/Y`, `LT`, `RT` с инверсией) по нажатию/отклонению.
* **🤖 Интеллектуальный авто-фокус и защита мотора Kinect:**
  Плавный поворот в один шаг, динамическая мертвая зона комфорта ($\pm 14^\circ$), ограничение диапазона $[-8^\circ, +14^\circ]$, автовозврат в 0° при потере скелета, аппаратная блокировка мотора (Motor Lock) и отключение ИК-подсветки при завершении сессии.
* **📱 Высокочастотный трекинг шлема 120 Hz (IMU) и аудио:**
  Android-приложение считывает показания `TYPE_GAME_ROTATION_VECTOR` (120 Гц, порт 9550), поддерживает `MediaCodec` (H.264 / HEVC), игнорирование выреза камеры, управление звуком телефона и микрофоном с ПК.
* **🎛️ VRFusion Control Center (Rust `eframe` / `egui`):**
  Нативная панель управления (`vrfusion_ui`): запуск VR в фоне без окна консоли, настройка оптики/кодека/битрейта/аудио, визуальный ремаппер контроллеров, управление Kinect и VR-оверлеем, сохранение всех настроек и геометрии окна.

---

## 📐 Архитектура портов и сетевых каналов

```
+-----------------------------------+               +-----------------------------------+
|          PC (Windows 11)          |               |     Phone (Samsung S21 FE)        |
|                                   |               |                                   |
| SteamVR Compositor                |               |  VRFusion App (Android)           |
|   └── Named Pipe (Raw RGBA 120Hz) |               |                                   |
|          │                        |               |                                   |
|        FFmpeg                     |  TCP 6004     |  Low-latency H.264 Decoder        |
|   └── NVENC H.264 Encoder ───────┼──────────────>│  └── Stereo SBS Render (120 Hz)   |
|                                   | (USB / Wi-Fi) |                                   |
| driver_vrfusion.dll (OpenVR)      |               |                                   |
|   ├── Kinect 360 Skeleton FBT     |  UDP 9550     |  IMU Sensor Service               |
|   └── HMD Orientation Receiver <──┼───────────────┤  └── Fast Quaternion Stream (120Hz)
|                                   |               |                                   |
| VRFusion Control Center (GUI)     |  UDP/TCP 9552 |  Settings & Touch HUD             |
|   └── Driver UDP API (9555) <────>│<─────────────>│  └── IPD / HUD / Volume Center    |
+-----------------------------------+               +-----------------------------------+
```

| Порт | Протокол | Направление | Описание |
|---|---|---|---|
| **9550** | UDP | Телефон $\rightarrow$ ПК | Пакеты ориентации IMU (120 Гц, кватернион $W, X, Y, Z$) |
| **6004** | TCP | ПК $\rightarrow$ Телефон | Видеопоток до 120 FPS Stereo H.264 / HEVC (NVENC) |
| **9552** | UDP / TCP | ПК $\leftrightarrow$ Телефон | Командный протокол (IPD, масштаб, кодек, звук/микрофон, сброс) |
| **9555** | UDP | Control Center $\leftrightarrow$ Driver | Телеметрия драйвера, ремаппер XInput, мотор Kinect, IPD |
| **9557** | UDP | Control Center $\leftrightarrow$ Overlay | Управление VR-оверлеем (радар, сетка пола, камера Kinect в VR) |

---

## 🚀 Быстрый старт

### 1. Подготовка оборудования
1. Подключите телефон и ПК к общей сети. Для передачи видео по USB дополнительно подключите кабель и разрешите отладку по USB. Для автостарта приложения по Wi-Fi включите и заранее настройте Wireless Debugging.
2. Подключите датчик Xbox 360 Kinect через USB-адаптер с питанием 12V.
3. Установите FFmpeg с NVENC (`ffmpeg.exe` рядом с лаунчером или в `PATH`). Для автостарта Android положите ADB в `platform-tools`. Эти исполняемые файлы могут отсутствовать в ZIP релиза.

### 2. Запуск в 1 клик
Запустите `VRFusion_Control_Center.bat` (или `Start_VR_Session.bat`).

Для стендовой проверки задержки запустите в PowerShell `./Start_VR_Session.ps1 -ExperimentalFrameMarker`. Этот режим добавляет маркер после каждого кодированного кадра; обновление APK не требуется. Без ключа используется прежний поток. Чтобы вернуться к нему, остановите сессию и запустите её без ключа.

Центр управления автоматически:
* Использует один однозначно выбранный телефон через ADB или указанный адрес телефона для Wi-Fi;
* Настроит проброс портов и свяжется с телефоном;
* Запустит приложение `com.vrfusion.tracker` на смартфоне;
* Инициализирует драйвер SteamVR с поддержкой Kinect FBT;
* Поднимет NVENC 120 FPS стерео-трансляцию.

Control Center в фоне проверяет и переподключает только сохранённый ADB-адрес. Телефон должен быть заранее сопряжён. Для Wireless Debugging сохраните IP без порта: если Android сменит порт, Control Center найдёт службу отладки по этому IP. При вводе `IP:порт` фоновая проверка использует только указанный порт. Для прямого Wi-Fi укажите `VRFUSION_PHONE_IP`. При нескольких ADB-устройствах укажите `VRFUSION_ADB_SERIAL`; при неправильном выборе сетевого интерфейса задайте `VRFUSION_PC_IP`. Без ADB откройте VRFusion на телефоне сами и укажите IP ПК на экране трекинга. После изменения кодека перезапустите трансляцию: Android определяет новый поток по его заголовкам, но работающий NVENC-энкодер сам не переключается.

Строка состояния закреплена над всеми вкладками: телефон, ответ драйвера SteamVR, VR-оверлей и заряд.

**Остановить поток** отменяет запуск или повторы FFmpeg и завершает только процессы этой сессии. Зависший запрос ADB не держит кнопку бесконечно: клиент запроса отменяется, общий сервер ADB остаётся работать. Если не удалось подтвердить очистку USB-пробросов, Stop сообщает об ошибке. Уже открытый SteamVR не закрывается. Для полной остановки драйвера и Kinect выйдите из SteamVR отдельно. Радар показывает отсутствие свежих данных, если не получал актуальную карту. Не используйте его вместо безопасной игровой зоны.

### 3. Калибровка в шлеме
* Вставьте телефон в VR-кейс (очки).
* Посмотрите прямо перед собой и нажмите **кнопку громкости (+ или -)** на телефоне — ориентация мгновенно сцентрируется.
* Коснитесь экрана смартфона один раз, чтобы скрыть служебный HUD со счетчиками.
* Для сброса наклона Kinect нажмите **0° Горизонт** в панели Control Center.

---

## 🛠️ Сборка проекта

### Требования
* **ОС драйвера и Control Center:** Windows 10/11 x64
* **Компилятор C++:** Visual Studio 2022 (MSVC v143 x64)
* **SDK:** Microsoft Kinect for Windows SDK v1.8
* **Android:** PowerShell на Windows или Linux, Java JDK 17+, Android SDK `android-34` и Build-Tools `34.0.0`
* **Rust:** `cargo` / `rustc` (для сборки `vrfusion_ui` и `vrfusion_overlay`)

### Сборка Rust Control Center и VR Оверлея
```powershell
cargo build --locked --release --manifest-path ./vrfusion_ui/Cargo.toml
cargo build --locked --release --manifest-path ./vrfusion_overlay/Cargo.toml
```

Запускайте команды из корня репозитория. Обновление исходников не обновляет уже запущенное окно. Закройте старый Control Center и откройте `VRFusion_Control_Center.bat` после успешной сборки. Драйвер, установленный в SteamVR, обновляется отдельно.

### Сборка драйвера SteamVR (`driver_vrfusion.dll`)
Выполните скрипт сборки:
```cmd
build_driver.bat
```
Скрипт автоматически скомпилирует `driver_vrfusion.dll` и скопирует его в директорию `SteamVR\drivers\vrfusion\bin\win64\`.

### Сборка приложения Android (`VRFusion.apk`)
Соберите APK в отдельный файл через PowerShell:
```powershell
./build_apk.ps1 -SkipInstall -OutputPath ./build/VRFusion-local.apk
```

Скрипт собирает исходники из `app_src`, упаковывает ресурсы и проверяет подпись APK. По умолчанию пишет новый файл `build/VRFusion.apk`, не перезаписывает существующий APK и не обращается к телефону. `-Plan` проверяет пути без запуска сборки. `-JavaHome` и `-SdkRoot` позволяют указать расположение инструментов. Установка выполняется только по явной команде `-Deploy -DeviceSerial <serial>`.

### Проверки без оборудования

Обычная CI проверяет синтаксис PowerShell, сборку APK, математику трекинга и сценарии запуска с заглушками. Это не заменяет запуск SteamVR с телефоном, NVENC, Kinect и XInput. Скрипты диагностики Kinect в `tests/` отправляют команды реальному драйверу при явном запуске. Не включайте их в фоновый прогон.

### Проверка пола

Камера Kinect измеряет плоскость в своих координатах; SteamVR использует отдельно откалиброванную точку стояния. Чтобы проверить совпадение, удерживайте Kinect неподвижным, используйте режим стоя и сравните сетку в работающем SteamVR с физической отметкой на полу. Отсутствие свежих данных или ровная сетка на экране сами по себе совпадение не подтверждают. Не меняйте границы игровой зоны по одному показанию радара.

---

## 📁 Структура репозитория

```
VRFusion/
├── .github/                     # GitHub Actions CI & шаблоны Issues
│   ├── workflows/ci.yml         # Сборка APK и проверки без оборудования
│   └── ISSUE_TEMPLATE/          # Шаблоны баг-репортов и предложений
├── AndroidApp/                  # Исходный Android-проект
├── app_src/                     # Исходный код приложения VRFusion (Java, AndroidManifest, res)
├── driver_vrfusion/             # Исходный код C++ драйвера SteamVR
│   ├── openvr/                  # Заголовочные файлы OpenVR Driver API
│   ├── resources/               # Манифесты драйвера, иконки статусов и профили ввода
│   └── src/driver_vrfusion.cpp  # Основной код драйвера (Display, Kinect FBT, Named Pipe)
├── platform-tools/              # Утилиты Android Debug Bridge (ADB)
├── tests/                       # Диагностические тесты Kinect и скрипты проверки
├── build_driver.bat             # Скрипт сборки драйвера SteamVR
├── build_driver.ps1             # PowerShell-сборщик драйвера
├── build_apk.ps1                # Сборщик Android APK; установка только по явному флагу
├── vrfusion_ui/                 # Нативный Rust GUI (VRFusion Control Center)
├── vrfusion_overlay/            # Нативный Rust OpenVR оверлей (радар, пол, камера)
├── Start_VR_Session.bat         # 1-Click запуск VR сессии
├── Start_VR_Session.ps1         # Логика запуска ADB, SteamVR и FFmpeg NVENC пайплайна
├── Stop_VR_Session.bat          # Остановка трансляции и дочерних процессов VRFusion
├── VRFusion_Control_Center.bat  # Быстрый запуск панели управления
├── CONTRIBUTING.md              # Руководство по участию в проекте
├── LICENSE                      # Лицензия MIT
└── README.md                    # Документация проекта
```

---

## 📜 Лицензия

Проект распространяется под открытой лицензией **MIT**. Подробности в файле [LICENSE](LICENSE).
