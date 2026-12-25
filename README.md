# VRFusion 🥽

[![Release](https://img.shields.io/github/v/release/MishkaTeva/VRFusion?color=00e676&label=Release&logo=github)](https://github.com/MishkaTeva/VRFusion/releases/latest)
[![SteamVR](https://img.shields.io/badge/SteamVR-2.x%20Ready-0070BA?logo=steam)](https://store.steampowered.com/app/250820/SteamVR/)
[![Display](https://img.shields.io/badge/Display-Adaptive%20FPS-76B900?logo=nvidia)](https://github.com/MishkaTeva/VRFusion)
[![Tracking](https://img.shields.io/badge/FBT-Xbox%20360%20Kinect-107C41?logo=xbox)](https://github.com/MishkaTeva/VRFusion)
[![Client](https://img.shields.io/badge/Client-Android%20APK-3DDC84?logo=android)](https://github.com/MishkaTeva/VRFusion/releases/latest)
[![Driver](https://img.shields.io/badge/Driver-C%2B%2B17%20OpenVR-00599C?logo=c%2B%2B)](https://github.com/MishkaTeva/VRFusion)
[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
[![CI](https://github.com/MishkaTeva/VRFusion/actions/workflows/ci.yml/badge.svg)](https://github.com/MishkaTeva/VRFusion/actions)

**High-performance DIY SteamVR System: Adaptive NVENC Stereo Streaming up to 120 FPS, Android HMD, Xbox 360 Kinect Full Body Tracking (FBT) & Unified Control Center.**

*Единая высокопроизводительная VR-система с адаптивным видеопотоком до 120 FPS на базе смартфона (Samsung Galaxy S21 FE), нативного драйвера SteamVR и трекинга тела через Xbox 360 Kinect.*

---

## 🇬🇧 English Quick Start & Features

- **Hardware:** Android phone with a MediaCodec decoder supporting the selected H.264/HEVC resolution and frame rate (AMOLED 90/120Hz recommended), NVIDIA GPU (NVENC), optional Xbox 360 Kinect for Full Body Tracking (8 trackers) + XInput gamepad for VR controllers.
- **Language:** Auto-detects Windows/Android OS locale (`EN` / `RU`) with instant **`🌐 EN | RU`** toggle in the Control Center header.
- **Key Features:**
  - **Direct SteamVR Virtual Display** (recommended `1080×1080` render target per eye, `1080×1080` output viewport per eye, one `2160×1080` side-by-side stereo frame at up to 120 FPS via Named Pipe → NVENC `H.264`/`HEVC` → phone `MediaCodec` over USB or Wi-Fi).
  - **Adaptive video frame rate:** Follows the phone’s actual active refresh rate during a VR session without overriding battery saver or restarting SteamVR. The configured FPS is a ceiling, not a forced display mode.
  - **6DoF / Sensor Fusion:** Phone `GAME_ROTATION_VECTOR` + real `TYPE_GYROSCOPE` prediction, Neck-Pivot rotation model, automatic Yaw-drift compensation, and 180° back-facing Kinect auto-flip.
  - **30→120 Hz Interpolation & Haptics:** Smooth pose interpolation for controllers & FBT trackers + real SteamVR haptic vibration forwarded to XInput gamepad.
  - **Rust VR Safety Overlay:** Real-time 3D depth room radar & holographic floor grid inside SteamVR.
- **1-Click Launch:**
  1. Install [`VRFusion.apk`](https://github.com/MishkaTeva/VRFusion/releases/latest) on your Android phone (enable USB or Wireless Debugging).
  2. Copy `driver_vrfusion` to `<SteamVR>\drivers\vrfusion` (or run `build_driver.bat`).
  3. Launch `vrfusion_ui/target/release/vrfusion_ui.exe` and click **`▶ Start VR`**.
  4. Press **Volume +/-** on the phone to recenter your view.
  5. USB carries video and TCP control. Keep the phone on the same network as the PC for UDP head tracking.

The `2160×1080` stream contains two square eye images (1:1 each), not a 1920×1080 Full HD desktop image. SteamVR may render at a different resolution depending on its render scale; the output viewports and encoded frame have the fixed sizes above. Android fits the stereo image to the physical phone display while preserving its aspect ratio; the panel itself does not have to be 2160×1080. The new stereo frame contains 12.5% more pixels than the previous 1920×1080 stream. Actual throughput depends on the encoder, decoder, display refresh rate and transport; 120 FPS is a target, not a guarantee.

The Android client reports the active physical display refresh rate in Hz as `DISPLAY_HZ` in the existing TCP `GET_STAT` reply (port 9552, direct Wi-Fi or the ADB USB forward). The PC launcher uses the lower of that rate, the configured FPS ceiling, and the source cadence. The current native SteamVR source is nominally 120 FPS. Enter a numeric **Stream FPS limit** in the Control Center (1–240 FPS, up to three decimal places, dot or comma); it takes effect at the next session launch. The default configured ceiling is 120 FPS; the target can be any valid fractional rate at or below both the ceiling and the source. Initial telemetry is used before launching FFmpeg if a valid response arrives within the bounded initial poll. The optional CLI `-OutputFps 75.5` also sets a ceiling, not a forced frame rate. There is no 60/90/120 whitelist; finite valid fractional rates are supported (normalized to three decimal places). For example, with a ceiling of 120, reported refresh rates of 120 → 60 → 75.5 → 90 → 120 Hz produce the corresponding stream targets. These are example rates, not a claim that every panel supports them. The launcher polls the phone (250 ms between requests, 500 ms request timeout) and requires two successive valid matching rates before replacing only its FFmpeg encoder. SteamVR, the Android app, and the VR session stay running, although a brief video reconnect can occur. An older client without display telemetry uses the configured/source ceiling; after receiving valid telemetry, temporary missing or invalid replies retain the last valid target rather than triggering a restart. No Android power or display settings are changed by the adaptation. Encoder output, decoder throughput, and physical display refresh are separate measurements; actual delivered FPS depends on hardware and transport.

Use the driver, PC launcher, Control Center and Android client from the same revision/release. The raw RGBA pipe uses a fixed frame size (9,331,200 bytes per 2160×1080 frame instead of 8,294,400 bytes). The new stream pipe (`\\.\pipe\vrfusion_stream_sbs2160`) and mirror pipe (`\\.\pipe\vrfusion_mirror_sbs2160`) have distinct names so the previous 1920×1080 driver cannot accidentally connect to the new consumers. There is no fallback to the old pipe names. If the launcher or preview cannot connect after upgrading, rebuild and update the driver installed in SteamVR. An older published release may still use the previous format.

---

## 📥 Загрузка (Quick Download)

Готовый клиент для Android доступен в разделе релизов:
* **[Скачать VRFusion.apk (v2.1.0)](https://github.com/MishkaTeva/VRFusion/releases/latest)**

Проверьте, что версия релиза поддерживает стереопоток 2160×1080. Старый релиз может использовать прежний формат; для нового потока из текущих исходников соберите все компоненты вместе по инструкции ниже.

---

## 🌟 Основные возможности

* **⚡ Прямой стерео-стриминг 2160×1080 до 120 FPS (H.264 / HEVC NVENC):**
  Рекомендуемое разрешение рендера SteamVR — 1080×1080 на глаз; каждый выходной вьюпорт также 1080×1080 (1:1). В один стереокадр SBS (Side-by-Side, левый и правый глаз рядом) упаковываются два квадратных изображения, всего 2160×1080. Захват кадров напрямую из виртуального дисплея композитора SteamVR через именованный пайп (`\\.\pipe\vrfusion_stream_sbs2160`). Аппаратное кодирование через NVIDIA NVENC (`h264_nvenc` / `hevc_nvenc`, профиль `ull`, настраиваемый битрейт `10–150 Мбит/с` или режим без лимита `CQP 18`) с передачей по USB (ADB) или Wi-Fi (порт 6004).
* **🔄 Адаптивная частота видеопотока:**
  Во время VR-сессии лаунчер подбирает целевой FPS по реально активной частоте физического экрана (в том числе при включении/выключении энергосбережения), не меняя системные настройки Android. Заданное значение FPS — верхний предел. Целевая частота равна минимуму из частоты экрана, заданного предела и частоты источника; у текущего нативного драйвера SteamVR источник номинально 120 FPS. Дополнительные кадры выше частоты источника искусственно не создаются. Нет списка только из 60/90/120 Гц: допустимы и дробные значения (нормализация до трёх знаков после запятой), которые сообщает дисплей. Например, при пределе 120 последовательность 120 → 60 → 75,5 → 90 → 120 Гц меняет целевой FPS соответственно (если экран действительно сообщает эти частоты). Лаунчер опрашивает телефон (интервал 250 мс, тайм-аут запроса 500 мс); после двух одинаковых корректных ответов при смене частоты перезапускается только энкодер FFmpeg, без перезапуска SteamVR или приложения. Возможен короткий разрыв картинки при переподключении. Старый клиент без телеметрии использует заданный предел с учётом источника, а временная потеря или некорректный ответ после получения телеметрии сохраняют последний целевой FPS, не вызывая лишнего перезапуска.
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

Физическое разрешение дисплея телефона и разрешение видеопотока — разные величины. Android вписывает кадр с сохранением пропорций. Масштаб рендера SteamVR может отличаться от рекомендуемых 1080×1080 на глаз, но выходные вьюпорты и размер кодируемого кадра остаются фиксированными. По сравнению с прежним потоком 1920×1080 число пикселей выросло на 12,5%; достижимый FPS зависит от производительности ПК, декодера телефона, частоты экрана и соединения.

```
+-----------------------------------+               +-----------------------------------+
|          PC (Windows 11)          |               |     Phone (Samsung S21 FE)        |
|                                   |               |                                   |
| SteamVR Compositor                |               |  VRFusion App (Android)           |
|   └── Named Pipe (2160×1080 RGBA) |               |                                   |
|          │                        |               |                                   |
|        FFmpeg                     |  TCP 6004     |  Low-latency H.264 Decoder        |
|   └── Adaptive NVENC Encoder ───┼──────────────>│  └── Stereo SBS (active Hz)       |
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
| **6004** | TCP | ПК $\rightarrow$ Телефон | Стереопоток SBS 2160×1080 (1080×1080 на глаз), H.264 / HEVC (NVENC), до 120 FPS |
| **9552** | UDP / TCP | ПК $\leftrightarrow$ Телефон | Командный протокол (IPD, масштаб, кодек, звук/микрофон, сброс); в ответе TCP `GET_STAT` поле `DISPLAY_HZ` сообщает активную частоту экрана в Гц |
| **9555** | UDP | Control Center $\leftrightarrow$ Driver | Телеметрия драйвера, ремаппер XInput, мотор Kinect, IPD |
| **9557** | UDP | Control Center $\leftrightarrow$ Overlay | Управление VR-оверлеем (радар, сетка пола, камера Kinect в VR) |

---

## 🚀 Быстрый старт

### 1. Подготовка оборудования
1. Подключите телефон и ПК к общей сети. Для передачи видео по USB дополнительно подключите кабель и разрешите отладку по USB. Для автостарта приложения по Wi-Fi включите и заранее настройте Wireless Debugging.
2. Подключите датчик Xbox 360 Kinect через USB-адаптер с питанием 12V.
3. Установите FFmpeg с NVENC (`ffmpeg.exe` рядом с лаунчером или в `PATH`). Для автостарта Android положите ADB в `platform-tools`. Эти исполняемые файлы могут отсутствовать в ZIP релиза.

### 2. Запуск в 1 клик
Запустите `VRFusion_Control_Center.bat` (или `Start_VR_Session.bat`). Используйте драйвер, лаунчер ПК и Android-клиент из одной ревизии или одного релиза. У сырого RGBA-потока фиксированный размер кадра (9 331 200 байт вместо 8 294 400). Для нового формата изменены имена каналов видеопотока (`\\.\pipe\vrfusion_stream_sbs2160`) и зеркала предпросмотра (`\\.\pipe\vrfusion_mirror_sbs2160`), поэтому старый драйвер 1920×1080 не сможет подключиться к новым потребителям. Возврата к прежним именам каналов нет. Если после обновления лаунчер или предпросмотр не подключается, пересоберите и обновите установленный в SteamVR драйвер; используйте Control Center той же ревизии.

Для стендовой проверки задержки запустите в PowerShell `./Start_VR_Session.ps1 -ExperimentalFrameMarker`. Этот режим добавляет маркер после каждого кодированного кадра; обновление APK не требуется. Без ключа используется прежний поток. Чтобы вернуться к нему, остановите сессию и запустите её без ключа.

Центр управления автоматически:
* Использует один однозначно выбранный телефон через ADB или указанный адрес телефона для Wi-Fi;
* Настроит проброс портов и свяжется с телефоном;
* Запустит приложение `com.vrfusion.tracker` на смартфоне;
* Инициализирует драйвер SteamVR с поддержкой Kinect FBT;
* Поднимет стереотрансляцию 2160×1080 через NVENC и будет подстраивать её целевой FPS под частоту экрана телефона в пределах заданного FPS и частоты источника.

Control Center в фоне проверяет и переподключает только сохранённый ADB-адрес. Телефон должен быть заранее сопряжён. Для Wireless Debugging сохраните IP без порта: если Android сменит порт, Control Center найдёт службу отладки по этому IP. При вводе `IP:порт` фоновая проверка использует только указанный порт. Для прямого Wi-Fi укажите `VRFUSION_PHONE_IP`. При нескольких ADB-устройствах укажите `VRFUSION_ADB_SERIAL`; при неправильном выборе сетевого интерфейса задайте `VRFUSION_PC_IP`. Без ADB откройте VRFusion на телефоне сами и укажите IP ПК на экране трекинга. После изменения кодека перезапустите трансляцию: Android определяет новый поток по его заголовкам, но смена кодека не выполняется автоматически. При смене частоты дисплея перезапускать трансляцию вручную не нужно: лаунчер сам подстраивает энкодер.

В Control Center поле **Лимит FPS потока** принимает числовое значение от 1 до 240 FPS (до трёх знаков после запятой, точка или запятая); по умолчанию задан лимит 120 FPS; целевой FPS может быть любым допустимым дробным значением не выше лимита и частоты источника. Изменение лимита применяется при следующем запуске VR-сессии, а адаптация под текущую частоту дисплея работает автоматически во время самой сессии. Для запуска из PowerShell можно задать лимит, например `./Start_VR_Session.ps1 -OutputFps 75.5`. Значение выше частоты источника не создаёт лишние кадры.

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

### Проверка адаптивной частоты на телефоне

Для проверки именно физического дисплея и полного видеотракта запустите VR-сессию с совместимым Android-клиентом и установите достаточный предел FPS. Сравните активную частоту экрана с целевым FPS потока при переключении энергосбережения или режима частоты вручную, например 120 → 60 → 120 Гц. Следите за восстановлением изображения, работой SteamVR и показаниями декодера после переключения; целевой FPS сам по себе не подтверждает, что каждый кадр дошёл до экрана. Автоматические тесты с заглушкой статуса телефона не проверяют фактический MediaCodec, физический дисплей и стабильность сети. Система адаптации не отключает энергосбережение.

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
