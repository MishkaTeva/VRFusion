# VRFusion

[![CI](https://github.com/MishkaTeva/VRFusion/actions/workflows/ci.yml/badge.svg)](https://github.com/MishkaTeva/VRFusion/actions)
[![Releases](https://img.shields.io/github/v/release/MishkaTeva/VRFusion?label=release)](https://github.com/MishkaTeva/VRFusion/releases)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

**DIY SteamVR headset with an Android phone, adaptive stereo video, optional Kinect full-body tracking, and a native Windows Control Center.**

VRFusion turns a compatible Android phone in a VR viewer into a SteamVR display and orientation sensor. A Windows OpenVR driver presents two square eye images, an NVIDIA encoder streams them to the phone, and an Xbox 360 Kinect can provide body and positional tracking. This is a DIY system, not a certified VR headset.

**VR-система для SteamVR на базе Android-смартфона:** адаптивная стереотрансляция, отслеживание ориентации, опциональный трекинг тела через Kinect Xbox 360 и нативный центр управления Windows.

[English](#english) · [Русский](#русский) · [Build / Сборка](#build--сборка) · [Tests / Проверки](#tests--проверки) · [Documentation / Документация](#documentation--документация)

---

## English

### What is implemented

| Component | Purpose |
| --- | --- |
| Stereo video | Two **1080 × 1080** eyes in one fixed **2160 × 1080** SBS frame; H.264 or HEVC with NVIDIA NVENC. |
| GPU fast path | Direct D3D11 shared textures → NVENC; compatible modes avoid raw-frame CPU readback. A same-mode FFmpeg fallback is available for ordinary supported codecs. |
| Adaptive refresh | Follows the selected phone's actual refresh rate, including fractional values. Target: up to 120 FPS, subject to source, encoder, decoder and transport. |
| Phone tracking | Quaternion orientation, gyroscope prediction, neck-offset model and explicit recentering; Kinect adds positional/body evidence when available. |
| Kinect FBT | Eight virtual tracker roles: waist, chest, feet, knees and elbows. Optional calibration, interpolation and body-selection guards; an empty skeleton frame is not tracked-body evidence. |
| Controllers | XInput gamepad mappings and haptics, with input-route ownership safeguards. |
| Control Center and overlay | Native Rust UI (EN/RU), selected-device status, optics, input/calibration controls and optional OpenVR room radar/floor/camera views. |
| Optional audio | Selected Windows playback to phone (PCM16 stereo, 48 kHz), and separately opt-in phone microphone reception (stereo when confirmed, otherwise mono). No virtual Windows sound-card endpoints. |

### Requirements

- **PC:** Windows 10/11 x64, SteamVR, an NVIDIA GPU and a compatible NVENC driver. The current native GPU path is D3D11, not Linux, D3D12 or an AMD/Intel hardware encoder.
- **Phone:** Android 7.0+ (API 24; current APK targets API 34), hardware MediaCodec decoding capable of the selected codec, resolution and rate; a VR viewer. Capability reporting varies by Android version. A 90/120 Hz panel is useful but not required.
- **Network:** a trusted local Wi-Fi/Ethernet network with stable phone ↔ PC connectivity. Optional USB debugging/ADB provides video/control via TCP forwarding; the selected phone's IMU still travels over its verified Wi-Fi IPv4/UDP route.
- **Kinect (optional):** Xbox 360 Kinect v1 with the correct powered USB adapter, Kinect for Windows SDK 1.8 on Windows, adequate room and line of sight. XInput gamepad is optional.
- **Tools:** compatible FFmpeg with NVENC for the fallback path; HDR conversion requires appropriate filters such as zscale. Only the raw HDR10+ fallback additionally needs Python 3.10+ and NumPy.

### Start a session

1. Use matching PC and Android components from **one revision or compatible release**. See [releases](https://github.com/MishkaTeva/VRFusion/releases) and [build instructions](#build--сборка). A source commit is not a new binary release; a previously published APK or the root APK may be older.
2. Install the matching Android app on the intended phone, and install the matching driver into SteamVR. Build the Windows UI and the overlay before using them. Put the optional encoder/helper binaries at their documented launcher paths.
3. Connect the phone to the same local network. For USB video/control, enable USB debugging and accept ADB authorization on that phone; for wireless ADB, pair it explicitly. You can also use direct Wi-Fi and open the Android app manually.
4. Open **VRFusion_Control_Center.bat**. Choose the exact phone via discovery or manual address/ADB serial, then choose codec, bitrate (5–150 Mbps CBR or CQP18 mode) and FPS ceiling. Discovery itself does not start tracking, pair ADB or launch SteamVR. On the idle Dashboard, **ADB list** reads the already running local ADB daemon once; choosing an available exact row fills the address field only. Press Save to connect. The list expires after 10 seconds and does not start ADB, scan the network or connect a phone. Drag the divider of the left navigation panel to resize it (double-click to reset), or use **Sidebar width** in the top bar. The chosen width is remembered with the window geometry, even if a narrow window temporarily clamps it.
5. Press **Start VR**, fit the phone into the viewer and recenter with a volume button. For Kinect, a ready singleton can be selected automatically; when multiple sensors are detected, explicitly select a ready session-local slot. There is no silent sensor switch. New drivers display the current SDK readiness reason (for example insufficient USB bandwidth or missing power); older drivers still show basic readiness. Follow the calibration instructions and use a safe physical play area.
6. Press **Stop stream** to stop the owned session and its encoder/ADB forwards. This does not close an already-open SteamVR; exit SteamVR separately when you want the driver/Kinect to stop.

Useful launcher commands (run from the repository root):

```powershell
.\VRFusion_Control_Center.bat
.\Start_VR_Session.ps1 -ResolveUi
.\Start_VR_Session.ps1 -OutputFps 75.5
.\Stop_VR_Session.bat
```

The third command starts a session: 75.5 is a ceiling, not a forced display mode. See the [launcher](Start_VR_Session.ps1) for explicit device and audio options.

### Direct LAN without ADB

For a compatible source build, the Dashboard → Devices **Start VR via LAN only** action is separate from ordinary Start VR. Choose a freshly discovered, unambiguous private LAN IPv4 target and turn off phone audio. Open VRFusion on that phone and start tracking manually with the PC's local address. The launcher checks the PC's physical on-link source again before starting; it does not enumerate ADB devices, wake the phone, enable phone audio or start the phone service. Code **114** means the local route could not be verified. Discovery and local route verification do not prove phone identity or remote reachability. If the route is ambiguous, resolve the network configuration rather than expecting an automatic ADB fallback.

### Resolution, frame rate and color

Each eye remains square. The ordinary encoded stereo transport is fixed at 2160 × 1080, independent of the phone's physical panel dimensions. Android fits the image while maintaining its proportions. The older 1920 × 1080 stream is wire-incompatible; the current raw and mirror pipes have versioned SBS2160 names. Rebuild all components if upgrading across that boundary.

SteamVR receives a recommended per-eye ceiling rather than a hard limit on every game's render target. The launcher computes the largest even integer no greater than `min(1080, max(width,height)/2, min(width,height))` from the selected phone's physical display, respects a lower existing user limit and may link the phone's picture-scale preference. The temporary recommendation lease is restored or recovered on stop/crash; it does not change the fixed encoded geometry or permanently overwrite the user's scaling preference. See [render-cap watchdog](tools/render_cap/README.md).

The effective video target is the minimum of the configured ceiling, actual current phone refresh and source cadence (nominally 120 FPS). The ceiling accepts 1–240 FPS with up to three decimals, but it does not generate extra source frames. Unknown refresh starts conservatively at no more than 60 FPS; after valid telemetry, transient missing replies retain the last valid target. Two successive valid matching refresh reports confirm a change; it then restarts only the owned encoder, so a short decoder reconnect may occur. The Android power-saving setting is never overridden.

| Mode | Status and limitations |
| --- | --- |
| SDR H.264 / HEVC | Normal modes; native path when the selected device and helper meet the required gates, FFmpeg fallback otherwise. |
| HEVC Main10 SDR | 10-bit encoding of the SDR source. |
| HDR10 / HLG | SDR-derived PQ/HLG conversion; not native game HDR capture. Compatible selected-phone Main10/display support required. |
| HDR10+ | Experimental per-picture sampled dynamic metadata, with explicit Android access-unit acknowledgement. Native GPU path up to 120 FPS; raw fallback capped at 60 FPS. |
| Dolby Vision P8.1 | Experimental native-only sampled SDR → PQ with actual RPU metadata. Requires exact positive sender, selected display and decoder support. No silent HDR/SDR substitution on rejection; not certified and compatible-phone panel rendering is unverified. |

See the [native encoder](tools/native_nvenc/README.md), [HDR10+ fallback](tools/hdr10plus/README.md) and [Dolby Vision experiment](tools/dolby_vision/README.md). Advertised codec/profile/resolution limits (including 4K) are not measured sustainable decoding performance.

### Optional experiments and portable settings

These are explicit source-build features, not defaults or guarantees for a previously published APK:

| Optics action | Constraints |
| --- | --- |
| Start with SDR contrast | Native H.264/HEVC SDR, 1–60 FPS cap, CBR 5–150 Mbps, 1–40% strength for one session. No silent raw/HDR fallback. |
| Start with central quality | Native H.264 SDR, 1–60 FPS cap, CBR 5–150 Mbps; weights the virtual projection centre, not gaze or a measured lens centre. Cannot be combined with contrast or protected preview. |
| Start with HDR10 PiP | Explicit native HEVC Main10/PQ, selected ADB phone with confirmed HDR10 and refresh. Manually choose ready PiP within the launcher wait; no automatic camera activation or silent fallback. Synthetic RTX encoder/loopback verified; real camera/phone display not yet verified. |
| Start with view menu | In Controller, select a fixed XInput slot and explicitly unmap Back and Start. Start with view menu opens one session-scoped, view-only HMD panel on a 600 ms chord, after both virtual controllers acknowledge neutral input. Release both, then hold again to close. No automatic remapping, actions or haptics. Windows C++/Rust local transport tested; physical SteamVR/gamepad display not yet verified. |
| Start reading menu | Explicit alternative to the view menu. Larger 21-pixel labels replace the ordinary 14-pixel text in this reading mode; panel geometry and pointer mapping remain unchanged. Experimental stabilization applies only to its flat panel, using a read-only current OpenVR HMD orientation query and a bounded local correction (maximum 0.35°). Deliberate motion passes through; lost/changed reference, invalid or stale observations retire the lock and restore ordinary placement. Never changes published headset pose, world rendering, floor or FBT. Synthetic motion/ABI tests only; physical comfort not established. |
| Start with companion | Select a fixed gamepad slot and reserve Back / Start as for the view menu. Enter the exact **second** ADB serial, generate a one-time challenge, open Companion pointer on that phone, enter the challenge and arm locally, then Start with companion. The second phone only points within the visible VR menu: no game actions, OS cursor, HMD/IMU, mic or audio access. Stale input hides; exact owned ADB forward is removed. Hardware two-phone/VR test not yet performed. |
| Start protected test | Separate experimental USB video test, one selected authorized USB device, existing READY native producer and explicit certificate/video consent on PC and phone. H.264 SDR 1440 × 720, 60 FPS, 30 Mbps, up to 25 seconds. It starts neither SteamVR nor phone tracking. |

An encoded frame sent is not proof of phone display; live end-to-end video quality and latency for these experiments remain unverified. Cancel the protected test in either UI. See the [experiment procedures and evidence limits](docs/diagnostics.md#protected-usb-video-preview-experimental).

Use **Copy recipe / Paste recipe** to transfer opt-in optical geometry between compatible builds. PC import only loads a draft: review before separately applying or saving. Android idle Settings → Optics can copy or import the four local screen values (scale, vertical offset, divider and HUD scale), with an explicit review; Android import does not change PC IPD, neck, source shift or orientation. These anonymous recipes contain no route or identity and do not establish optical calibration. [Details](docs/diagnostics.md#g3n2-portable-anonymous-optics-recipes-control-center).

In the video settings, **My video presets** holds three local slots for codec, bitrate and FPS ceiling. Save the current values, load a compatible slot for the next start, replace or clear a slot explicitly. Changing or clearing a populated preset opens a local before/after review first; confirming uses the exact values shown, and a changed slot or draft cancels the review. Loading does not restart or modify the running stream. If a separate Control Center has changed the file, reload it before saving again. The local `vrfusion_stream_presets.json` and empty `vrfusion_stream_presets.lock` are excluded from source commits and portable packages. The audio endpoint selectors can be filtered by friendly names without changing the existing selection.

The wireless debugging address guide in Optics helps enter the connection-screen IPv4 address and port (not the pairing code or pairing port) into the unsaved target draft. Revert discards a draft; only the existing Save action changes the selected connection. Use **Find settings…** in the Control Center header to search Russian/English setting names and jump to a matching card without changing its values. For a blocked **Start VR**, Control Center now lists the active readiness blockers and manual remedies. Readiness means that a launch may be requested, not that the stream or HMD is already ready. A cold SteamVR start may wait up to the same 45-second startup budget for process and exact VRFusion-HMD identity, without changing settings for another headset. While waiting, the owned phone lease is renewed; cancellation still retires that lease.

For FBT fine adjustment, the XYZ editor focuses on one of eight roles, exposes its confirmed and draft axes, and restores or zeros a single draft row. Only the existing Apply/Reset actions affect the driver. The manual sole-fit plot shows entered measurements and the accepted numerical fit, with a checklist of the four depth intervals; it does not measure live accuracy. Explicit Kinect recentering requires a fresh tracked head and the current measured floor/tilt basis; a refused request changes neither center depth nor yaw. The optional `neck_offset_cli --independent-marker-model --compare-fixed-offsets` compares two fixed offsets on the same independent marker sweep without refitting or applying them (`--help` describes the input).

A rejected Android Start/Stop request now displays its own local status (not a service acknowledgment). The explicit playback-output check has a 3-second acquisition deadline and a 10-second historical result from successful read completion while the exact owned track and current panel remain eligible; scrolling to Copy does not require the Read button to stay visible. The phone HUD has a separate local **Sound** control next to Mic: it changes only local app playback and displays the reason, not system volume or PC mute. A complete single background tap toggles the HUD after a short double-tap window, while a complete nearby double tap recenters once without toggling it. The local display reset opens a before/default review first; confirmation is tied to the same visible settings, tracking scope and a 30-second deadline. It discloses the PC requests and does not claim delivery or undo. Android Settings includes **Show sections**, with a return-to-index action on each section. The navigation scrolls only within the current settings panel; it does not change settings or operate the stream. Canceling an APK download revokes the exact download and requests connection closure off the UI thread; platform cancellation is best effort. An explicitly enabled Kinect camera surface shows a neutral status card if fresh camera frames stop, then returns to live frames automatically when a current frame arrives; a disabled camera remains hidden. No old camera image is retained. The radar HUD distinguishes waiting, stale data, lost head tracking, missing grid and invalid distance, and does not present an old map as current. Optional [Kinect setup report](tools/diagnostics/kinect_metadata_map.md) and [VRChat FBT audit explanations](tools/vrchat/README.md) provide read-only reasons without activating sensors or changing profiles.

### What testing does and does not establish

- Previous integrated tests used **Samsung Galaxy S21 FE, Redmi Note 11 Pro and Redmi Note 8T**. Compatibility depends on OS/decoder/transport and selected mode; these are reference devices, not a compatibility guarantee for every Android handset.
- Synthetic NVIDIA GPU tests validated H.264/HEVC at 60 and 120 FPS, black standby/wake epochs, IDR recovery, and Main10 SDR/PQ/HLG encoding. A live SteamVR Home comparison reached near-120 unique scene frames in one compatible setup. This is not a guaranteed game FPS or an end-to-end latency number.
- Previous Samsung HDR10+ tests confirmed changing, PTS-correlated output metadata at the hardware decoder. That is decoder evidence, not proof of physical-panel tone mapping or native HDR. Both tested DV-negative phones were correctly rejected.
- Live Kinect tests confirmed sensor acquisition and fresh FBT evidence from a detected body. They do not prove absolute joint accuracy, comfort, floor correctness, or VRChat avatar calibration. Kinect can lose occluded joints and has a limited view.
- The audio transport has passed synthetic playback/lifecycle tests. Microphone and endpoint routing remain device-specific; phone PCM reception does not create a Windows/SteamVR microphone.
- CI and offline fixtures test code contracts, not actual phones, GPUs, SteamVR runtime, Kinect, or accessibility safety. Use the [diagnostics guide](docs/diagnostics.md) to distinguish evidence from assumptions.

---

## Русский

### Что умеет VRFusion

VRFusion объединяет смартфон в VR-очках, SteamVR и опциональный Kinect Xbox 360. ПК формирует стереокадр, кодирует его через NVENC, а телефон декодирует и показывает изображение. Ориентация головы поступает с датчиков телефона; Kinect при наличии измерений дополняет её пространственным положением и трекингом тела.

- **Видео:** два квадратных изображения 1080 × 1080, общий SBS-кадр 2160 × 1080; H.264 или HEVC. Нативный тракт D3D11 → NVENC избегает чтения сырого кадра через CPU при совместимой конфигурации. Для обычных режимов есть резервный тракт FFmpeg того же цветового режима.
- **Частота кадров:** адаптация к активной герцовке выбранного телефона, включая дробные значения. Цель до 120 FPS зависит от источника, кодировщика, декодера и сети.
- **Трекинг:** кватернионы телефона, гироскоп, модель смещения шеи, ручное центрирование; Kinect передаёт восемь ролей виртуальных трекеров (таз, грудь, стопы, колени и локти), если тело действительно обнаружено. XInput позволяет управлять виртуальными контроллерами и получать вибрацию.
- **Управление:** нативный Rust Control Center (RU/EN) с выбором телефона, оптикой, калибровкой, диагностикой и отдельным OpenVR-оверлеем (радар помещения, пол, режимы камеры). Радар не заменяет безопасную физическую зону.
- **Звук:** две независимые опциональные передачи: звук выбранного выхода ПК → телефон (стерео PCM16, 48 кГц) и приём микрофона телефона (стерео только при подтверждённой поддержке, иначе моно). Это пользовательский аудиомост, а не виртуальная звуковая карта Windows.

### Требования

| Компонент | Минимальная конфигурация / рекомендация |
| --- | --- |
| ПК | Windows 10/11 x64, SteamVR, NVIDIA с рабочим NVENC. Нативный GPU-тракт использует D3D11. |
| Смартфон | Android 7.0+ (API 24; целевой API 34), MediaCodec с аппаратным декодированием выбранного формата, VR-кейс. Экран 90/120 Гц желателен, но не обязателен. |
| Подключение | Общая доверенная локальная сеть; USB/ADB или Wi-Fi для видео. IMU всегда передаётся по физическому Wi-Fi IPv4 выбранного телефона. |
| Kinect и геймпад | Опционально Kinect Xbox 360 v1 с адаптером питания и Kinect SDK 1.8; XInput-геймпад. |
| Резервный видеотракт | FFmpeg с NVENC, для HDR-конверсии нужен соответствующий фильтр (zscale); только сырой HDR10+ требует Python 3.10+ и NumPy. |

### Быстрый старт

1. Соберите или возьмите **совместимые версии** драйвера, лаунчера, Control Center, оверлея и APK. Архив релизов: [Releases](https://github.com/MishkaTeva/VRFusion/releases); актуальные исходники и старый APK могут отличаться.
2. Установите драйвер SteamVR и APK именно на нужный телефон. Для USB разрешите отладку и подтвердите ADB на устройстве; для Wireless Debugging предварительно выполните сопряжение. При прямом Wi-Fi откройте приложение вручную.
3. Запустите `VRFusion_Control_Center.bat`. Выберите телефон через явный поиск или ручной адрес/ADB-ID, формат, битрейт (CBR 5–150 Мбит/с или CQP18) и лимит FPS. Сам поиск телефонов не запускает VR, трекинг или спаривание. На главной странице без активной сессии кнопка «ADB список» разово читает список уже запущенного локального ADB. Выбор доступной записи только заполняет адрес; для подключения нажмите «Сохранить». Список действует 10 секунд и сам не запускает ADB, не сканирует сеть и не подключает телефон. Перетащите границу левой панели, чтобы изменить её ширину; настройка сохраняется вместе с геометрией окна и не сбрасывается при временном сужении окна.
4. Нажмите **Start VR**, разместите смартфон в VR-очках и отцентрируйте вид кнопкой громкости. Единственный готовый Kinect может быть выбран автоматически; при нескольких обнаруженных датчиках явно выберите готовый слот текущей сессии, без тихого переключения. Новый драйвер показывает причину недоступности по данным SDK (например, недостаточную пропускную способность USB или отсутствие питания); старый драйвер сохраняет обычный статус готовности. Не считайте состояние ACTIVE доказательством трекинга тела.
5. Чтобы закончить, нажмите **Остановить поток** или запустите `Stop_VR_Session.bat`. Уже открытый SteamVR не будет закрыт автоматически; выйдите из него отдельно, чтобы остановить драйвер и Kinect.

Подробные команды сборки: [Build / Сборка](#build--сборка). Проверка пути к актуальному UI без запуска VR: `./Start_VR_Session.ps1 -ResolveUi`.

### Подключение только по LAN, без ADB

В совместимой сборке из исходников на панели выбора устройств доступно отдельное действие **Запустить VR только по LAN**. Выбери свежий однозначный частный IPv4-адрес телефона в локальной сети и отключи телефонный звук. Открой VRFusion на этом телефоне и вручную начни трекинг с локальным адресом ПК. Лаунчер повторно проверяет физический локальный маршрут до запуска; ADB не опрашивается, телефон не пробуждается, служба и звук телефона не запускаются автоматически. Код **114** означает, что локальный маршрут не подтверждён. Поиск и проверка маршрута не подтверждают личность телефона или его доступность. При неоднозначной сети исправь подключение, автоматического перехода на ADB не будет.

### Разрешение, FPS и цветовые режимы

Разрешение каждого глаза — 1:1, общий кадр обычного потока — 2160 × 1080. Физический экран телефона может иметь иные размеры; приложение сохраняет пропорции при выводе. Прежний формат 1920 × 1080 несовместим с новым именованным каналом; после обновления необходимо использовать компоненты одной ревизии.

Лаунчер определяет чётный потолок рекомендованного рендера SteamVR по физическому экрану выбранного телефона: `2 × floor(min(1080, max(width,height)/2, min(width,height))/2)`, с учётом уже установленного более низкого лимита и опциональной связи с масштабом картинки. Это рекомендация для рендера, а не жёсткий запрет для игры. Кодируемый кадр остаётся фиксированным; временный лимит восстанавливается после остановки или через механизм восстановления при сбое.

Лимит FPS принимает 1–240 с точностью до трёх десятичных знаков. Фактическая цель равна минимуму лимита, текущих герц экрана и частоты источника (номинально 120 FPS). Если герцовка не подтверждена, стартует не более 60 FPS; после валидной телеметрии краткая потеря ответа сохраняет последнее значение. Смена частоты подтверждается двумя последовательными одинаковыми валидными показаниями, после чего перезапускается только энкодер, возможен краткий переподъём декодера. Энергосбережение и частота экрана Android не меняются программой.

| Режим | Реализация |
| --- | --- |
| SDR H.264 / HEVC | Основные режимы; нативный NVENC при совместимости, иначе резервный FFmpeg. |
| HEVC Main10 SDR | 10-битный SDR; источник SteamVR остаётся SDR. |
| HDR10 / HLG | Конверсия SDR в PQ/HLG; нативный HDR игры не захватывается. |
| HDR10+ | Экспериментальные динамические метаданные каждого кадра по выборке; требуется подтверждение Android. Нативно до 120 FPS, сырой резерв до 60 FPS. |
| Dolby Vision P8.1 | Эксперимент SDR → PQ с RPU. Только при подтвердившихся возможностях энкодера, экрана и декодера; без подмены HDR/SDR. Нет сертификации и проверки воспроизведения на совместимой панели. |

Показания кодеков, профилей и 4K от Android — заявленные параметры, а не измеренный стабильный FPS. Подробнее: [NVENC](tools/native_nvenc/README.md), [HDR10+](tools/hdr10plus/README.md), [Dolby Vision](tools/dolby_vision/README.md).

### Дополнительные эксперименты и перенос настроек

Это отдельные действия в актуальных сборках из исходников, а не режимы по умолчанию или гарантия наличия в старом APK:

- **HDR10 PiP:** отдельный экспериментальный запуск HEVC Main10/PQ на GPU. Нужен выбранный через ADB телефон с подтверждёнными HDR10 и частотой обновления. PiP выбирается вручную после запуска; без автоматического включения камеры и отката на другой тракт. Синтетический поток RTX проверен, реальная камера и экран телефона ещё нет.
- **VR-меню:** в разделе геймпада выбери конкретный XInput-слот и явно освободи Back и Start. «Запуск с VR-меню» создаёт только панель просмотра на одну сессию: удержание 600 мс, после подтверждения нейтрального ввода обоими виртуальными контроллерами. Отпусти обе кнопки и повтори удержание для закрытия. Без автоматического переназначения, действий и вибрации. Локальный транспорт Windows C++/Rust проверен; реальный SteamVR и геймпад ещё не проверены.
- **Меню для чтения:** отдельный экспериментальный запуск VR-меню. Крупные подписи (21 вместо 14 пикселей) не меняют геометрию панели или указки. Стабилизация только плоской панели по текущей ориентации OpenVR (чтение, без изменения позы шлема), локальная коррекция до 0,35°. Намеренный поворот проходит без фильтра; при потере трекинга, смене базиса или устаревании наблюдения стабилизация прекращается до нового запуска. Физический комфорт ещё не подтверждён.
- **Телефон-указка:** укажи точный ADB ID отдельного второго телефона, выбери фиксированный слот геймпада и освободи Back / Start, создай одноразовый код в Control Center. На втором телефоне открой «Телефон-указка», введи код и разреши подключение локально, затем нажми «Запуск с телефоном-указкой». Только указатель на видимом VR-меню, без игровых команд, системной мыши, IMU, микрофона или замены HMD. При потере связи указка скрывается, удаляется только собственный ADB forward. Реальная проверка двух телефонов и шлема ещё не выполнялась.
- **Контраст SDR:** нативный H.264/HEVC SDR, ограничение 1–60 FPS, CBR 5–150 Мбит/с, сила эффекта 1–40% на один сеанс. Без тихого переключения на сырой тракт или HDR.
- **Качество в центре кадра:** нативный H.264 SDR, 1–60 FPS, CBR 5–150 Мбит/с. Веса привязаны к центру виртуальной проекции, а не к взгляду или измеренному центру линзы. Не совмещается с контрастом и защищённым тестом.
- **Защищённый USB-тест видео:** один выбранный авторизованный USB-телефон, уже готовый нативный источник и отдельное подтверждение сертификата и видеотеста на ПК и телефоне. H.264 SDR 1440 × 720, 60 FPS, 30 Мбит/с, до 25 секунд. SteamVR и трекинг телефона самостоятельно не запускаются; отмена доступна в обеих панелях.

Отправленный кодированный кадр не подтверждает отображение на телефоне. Сквозное качество изображения и задержка этих экспериментальных режимов остаются непроверенными на реальном VR. [Процедуры и границы проверок](docs/diagnostics.md#protected-usb-video-preview-experimental).

Для переноса оптики выбери **Копировать рецепт / Вставить рецепт**. Импорт на ПК меняет только черновик; применение и сохранение выполняются отдельно после проверки. В настройках оптики Android без активного сеанса можно копировать или импортировать четыре локальных значения экрана (масштаб, вертикальное смещение, разделитель и масштаб HUD), явно подтвердив сравнение. Импорт на телефоне не меняет IPD, смещение шеи, исходный сдвиг или ориентацию. Анонимный рецепт не содержит маршрута или идентификатора и сам по себе не подтверждает калибровку. [Подробнее](docs/diagnostics.md#g3n2-portable-anonymous-optics-recipes-control-center).

В настройках видео **Мои пресеты видео** содержат три локальных слота для кодека, битрейта и предела FPS. Сохрани текущие значения, загрузи совместимый слот для следующего запуска, явно замени или очисти его. Изменение или очистка занятого пресета сначала открывает сравнение до/после; подтверждение применяет именно показанные значения, изменение слота или черновика отменяет просмотр. Загрузка не перезапускает и не изменяет текущую трансляцию. Если другая панель Control Center изменила файл, перечитай его перед повторным сохранением. Локальные `vrfusion_stream_presets.json` и пустой `vrfusion_stream_presets.lock` не входят в исходные коммиты и переносимые пакеты. В списках аудиоустройств доступен поиск по отображаемому имени без изменения текущего выбора. Ширину боковой панели можно менять также через меню **Ширина панели** сверху или сбросить двойным щелчком по разделителю.

Помощник адреса беспроводной отладки в разделе оптики позволяет ввести IPv4 и порт именно с главного экрана подключения (не код или порт сопряжения) в несохранённый черновик. Отмена черновика не меняет связь; только существующая кнопка сохранения меняет выбранное подключение. Через **Найти настройку…** в заголовке Control Center можно искать русские и английские названия и переходить к нужному блоку без изменения значений. Если **Start VR** заблокирована, Control Center показывает реальные условия, мешающие запуску, и подсказки для ручной проверки. Готовность означает лишь возможность запросить запуск, а не уже работающий поток или шлем. При холодном запуске SteamVR действует единый лимит ожидания 45 секунд на процессы и подтверждение именно VRFusion HMD, без изменения настроек чужого шлема. На время ожидания продлевается только собственная сессия телефона; отмена завершает её.

Для точной подгонки FBT редактор XYZ показывает выбранный трекер из восьми, подтверждённые значения и черновик, позволяет восстановить или обнулить только его строку. Драйвер изменяют лишь существующие действия применения и сброса. График ручной подгонки стопы показывает введённые измерения и принятую численную аппроксимацию, а также заполненность четырёх интервалов глубины; это не измерение точности трекинга. Явное центрирование Kinect требует свежих данных отслеживаемой головы и актуального измеренного базиса пола и наклона; отказ не меняет глубину центра или yaw. Необязательный режим `neck_offset_cli --independent-marker-model --compare-fixed-offsets` сравнивает два фиксированных смещения шеи на одних независимых измерениях без повторного подбора и применения (`--help` описывает формат).

Отклонённый запрос запуска/остановки Android теперь имеет отдельное локальное сообщение, не подменяющее подтверждение сервиса. Явная проверка аудиовыхода имеет 3 секунды на получение данных и 10 секунд на просмотр результата после успешного чтения при сохранении точного владельца и активной панели; для прокрутки к кнопке копирования не требуется держать кнопку проверки на экране. На HUD телефона появился отдельный регулятор локального воспроизведения рядом с микрофоном; он показывает причину отключения, не меняет системную громкость или отключение звука с ПК. Одиночное завершённое касание фона переключает HUD после короткого окна ожидания двойного касания, а двойное завершённое касание центрирует обзор однократно, не переключая HUD. Локальный сброс экрана сначала показывает текущие и стандартные значения; подтверждение действует максимум 30 секунд для тех же настроек и состояния трекинга. Окно предупреждает о запросах к ПК, не обещая их доставку или отмену. В настройках Android есть кнопка **Показать разделы** и возврат к указателю из каждого раздела. Переход только прокручивает текущую панель, не меняет настройки и не управляет потоком. Отмена загрузки APK отзывает именно текущую загрузку и запрашивает закрытие соединения вне UI-потока; скорость отмены зависит от платформы. Явно включённая камера Kinect показывает нейтральную карточку состояния при отсутствии свежих кадров и возвращается к изображению только после поступления актуального кадра; выключенная камера скрыта. Старое изображение не сохраняется. HUD радара различает ожидание пакетов, устаревшие данные, потерю головы, отсутствие сетки и некорректное расстояние, не выдавая старую карту за текущую. [Отчёт по подключению Kinect](tools/diagnostics/kinect_metadata_map.md) и [пояснения аудита FBT VRChat](tools/vrchat/README.md) доступны для чтения без активации датчиков или изменения профилей.

### Что проверено

- В предыдущих интеграционных проверках участвовали Samsung Galaxy S21 FE, Redmi Note 11 Pro и Redmi Note 8T. Их результаты не гарантируют совместимость других телефонов или всех режимов.
- На стенде NVIDIA проверены H.264/HEVC при 60/120 FPS, переходы изображения в чёрный режим ожидания и обратно, IDR и Main10 SDR/PQ/HLG. В одном тесте SteamVR Home получена близкая к 120 FPS частота уникальных кадров; это не гарантия FPS в играх.
- На Samsung получены изменяющиеся HDR10+ метаданные на выходе аппаратного декодера с привязкой к PTS. Это не измерение физической яркости/тонмаппинга панели и не захват HDR игры. Несовместимые телефоны отклоняют Dolby Vision.
- Реальные тесты Kinect подтвердили получение кадров и свежие данные FBT при обнаружении тела. Точность суставов, соответствие аватару, удобство и безопасность комнаты требуют отдельных проверок. Пустой кадр не подтверждает FBT.
- Синтетические проверки звукового потока не подтверждают универсальную работу микрофона. Приём PCM не создаёт виртуальный микрофон Windows.
- CI и офлайн-тесты проверяют контракты и алгоритмы, но не заменяют реальный запуск SteamVR с оборудованием.

---

## Architecture / Архитектура

```text
Windows PC                                      Android phone
SteamVR compositor                              VRFusion app
  │  2160 × 1080 SBS                                │
  ├─ D3D11 shared textures ─┐                       │
  └─ versioned RGBA pipe ───┴─ NVENC ── TCP 6004 ─► MediaCodec
OpenVR driver ◄────────────────────── UDP 9550 ─── IMU
  ├─ Kinect v1 skeleton / FBT (optional)
  └─ XInput controllers (optional)
Control Center ◄───────────────────── TCP/UDP 9552 ─► phone control
  ├─ driver telemetry/control (UDP 9555)
  └─ overlay control (UDP 9557); radar data (UDP 9556)
```

The launcher owns the session and coordinates the selected peer, transport, encoder and temporary render-cap lease. Native and raw encoders do not own one stream simultaneously. The exact selected physical IPv4 is bound to the driver before the encoder starts; IP filtering is source selection, not cryptographic device authentication.

Лаунчер управляет только своей сессией и связывает выбранный телефон, транспорт, энкодер и временный лимит рендера. Привязка IMU по точному физическому IPv4 предотвращает случайное управление от другого телефона, но не является криптографической аутентификацией.

| Port | Protocol | Purpose / Назначение |
| --- | --- | --- |
| 6004 | TCP | Encoded stereo video / стереовидео |
| 6005 | TCP | Optional session audio / опциональный звук |
| 9550 | UDP | Phone IMU → PC / ориентация телефона |
| 9552 | TCP/UDP | Phone control and status / команды, `GET_STAT` |
| 9553 | UDP | Explicit local phone discovery / поиск и опрос возможностей |
| 9555 | UDP | Driver command and telemetry / команды и состояние драйвера |
| 9556 | UDP | Driver → radar overlay / данные радара |
| 9557 | UDP | Overlay control / управление оверлеем |

Keep these services on the trusted local network. Do not expose them directly to the Internet. Open only required firewall routes, and use USB/ADB forwards owned by the session.

Используйте доверенную локальную сеть, не пробрасывайте эти сервисы напрямую в Интернет. Открывайте только необходимые правила и пробросы портов.

---

## Build / Сборка

Build the matching components from repository root. **A build is not an installation.** The portable Control Center shows download progress and allows cancellation until verified installer handoff. Android shows verification at 100%; installation still requires an explicit gesture and validation. Stop SteamVR before replacing its driver, close the older Control Center/overlay before replacing their executables, and keep the Android package signature compatible when updating an existing installation.

Собирайте компоненты одной ревизии из корня репозитория. Сборка сама по себе не означает обновление установленной программы. В переносимой версии Control Center показывает прогресс скачивания обновления; до передачи проверенного архива установщику доступна отмена. На Android 100% загрузки означает проверку файла, а не установку. Установщик по-прежнему запускается только после явного действия и проверок. Перед обновлением драйвера закройте SteamVR, перед заменой UI/оверлея завершите старые экземпляры; для обновления Android нужна совместимая подпись APK.

### Toolchain

- Visual Studio 2022, MSVC v143 x64, C++17; Microsoft Kinect for Windows SDK v1.8 for the driver.
- Rust and Cargo for the Control Center and overlay.
- JDK 17+ (Java 8-compatible APK source), Android SDK platform 34 and Build-Tools 34.0.0, PowerShell for the APK.
- Python 3.10+ for Python diagnostics; FFmpeg/ffprobe where a fixture requires them.

### Windows driver and Rust applications / Драйвер и приложения

```powershell
# Build the driver without installing it / Сборка без установки
.\build_driver.ps1 -NoInstall

# Build UI and overlay / Сборка UI и оверлея
cargo build --locked --release --manifest-path .\vrfusion_ui\Cargo.toml
cargo build --locked --release --manifest-path .\vrfusion_overlay\Cargo.toml
```

The driver build produces `driver_vrfusion/bin/win64/driver_vrfusion.dll`. `-NoInstall` builds without inspecting SteamVR registration or installing. `.\build_driver.ps1 -Plan` only reports the intended existing registered runtime and driver destination; it does not compile or copy. For a nonstandard installation, use `.\build_driver.ps1 -SteamVrRuntime 'D:\SteamLibrary\steamapps\common\SteamVR' -Plan` and omit `-Plan` only if you intend to install. Normal installation requires a verified unique existing registered runtime or explicit runtime path, which is rechecked before copying. The BAT delegates to the same entry point, accepts `-NoInstall`, `--no-install`, `/NoInstall` and rejects unknown options.

The launcher prefers `vrfusion_ui/target/release/vrfusion_ui.exe` and `vrfusion_overlay/target/release/vrfusion_overlay.exe`, then the corresponding root release executable. Open the Control Center using `VRFusion_Control_Center.bat`. Run `Start_VR_Session.bat -CheckSetup` with the intended launch options to check local prerequisites and saved request constraints without ADB, SteamVR, locks or a build. `local_ready` does not prove a live phone, HMD, decoder or route; the normal launcher still performs its live checks.

Драйвер собирается в `driver_vrfusion/bin/win64/driver_vrfusion.dll`. `-NoInstall` не проверяет регистрацию SteamVR и не устанавливает драйвер. `.\build_driver.ps1 -Plan` лишь показывает обнаруженную папку существующего SteamVR и место установки, без компиляции и копирования. Для нестандартного каталога используй `.\build_driver.ps1 -SteamVrRuntime 'D:\SteamLibrary\steamapps\common\SteamVR' -Plan`; убери `-Plan`, только если намереваешься установить драйвер. Обычная установка требует однозначно зарегистрированную существующую папку либо явный путь, повторно проверяемый перед копированием. BAT вызывает тот же скрипт, поддерживает `-NoInstall`, `--no-install`, `/NoInstall` и отклоняет неизвестные параметры. Лаунчер сначала использует Rust EXE из каталогов `target/release`, затем EXE в корне релиза. Команда `Start_VR_Session.bat -CheckSetup` с нужными параметрами проверяет локальные зависимости и условия запроса без ADB, SteamVR, блокировок и сборки. `local_ready` не подтверждает наличие живого телефона, шлема, декодера или маршрута; при запуске остаются обычные проверки.

### Android APK

```powershell
# Validate paths without building / Проверка путей
.\build_apk.ps1 -Plan

# Build an APK into a new output file, no phone access
# Собрать APK без установки на телефон
.\build_apk.ps1 -SkipInstall -OutputPath .\build\VRFusion-local.apk
```

The active APK source is `app_src/`. The current manifest is package `com.vrfusion.tracker`, version 2.2.0 (20200), min SDK 24, target SDK 34. `BUILD_ID` in the selected client's status identifies the actual build, more reliably than an APK filename. The output path must not already exist. Use `-JavaHome` and `-SdkRoot` if needed; deployment requires the explicit `-Deploy -DeviceSerial <serial>` arguments.

Актуальные исходники APK находятся в `app_src/`. Имя пакета и версия манифеста не меняются при каждой диагностической сборке; фактический установленный клиент проверяется по `BUILD_ID`. Сборщик не перезаписывает существующий файл и устанавливает APK только по явной команде с точным ID устройства.

### Optional native helpers / Опциональные нативные модули

From a Visual Studio x64 Developer PowerShell, each builder expects a **new output directory**. It builds and runs its targeted pure tests; it does not install into SteamVR or touch phones.

Из Visual Studio x64 Developer PowerShell выполняйте сборку только в новый каталог. Скрипты запускают собственные целевые тесты, но не устанавливают компоненты автоматически.

```powershell
.\tools\native_nvenc\build.ps1 -OutputDir "$env:TEMP\vrfusion-nvenc-new"
.\tools\pc_audio\build.ps1 -OutputDir "$env:TEMP\vrfusion-audio-new"
.\tools\render_cap\build.ps1 -OutputDir "$env:TEMP\vrfusion-watchdog-new"
```

| Built executable | Expected launcher location |
| --- | --- |
| Native encoder | `tools/native_nvenc/vrfusion_gpu_consumer.exe` |
| Audio bridge | `tools/pc_audio/vrfusion_audio_bridge.exe` |
| Native restore watchdog | `tools/render_cap/vrfusion_render_cap_watchdog.exe` |

Explicitly place only verified matching build artifacts at these paths. Missing native encoder uses the compatible FFmpeg path for ordinary modes; Dolby Vision requires its separate matching serializer DLL and fails closed if unavailable. The audio bridge is optional and only owns explicitly enabled session directions. See the [audio guide](tools/pc_audio/README.md), [virtual audio driver plan](tools/pc_audio/VIRTUAL_AUDIO_DRIVER_PLAN.md) and [watchdog guide](tools/render_cap/README.md).

Размещайте только проверенные артефакты совместимой ревизии. Для обычного видео при отсутствии нативного энкодера используется резервный FFmpeg; эксперимент Dolby Vision требует отдельную DLL и не переключается на другой режим под тем же названием. Аудиомост работает только по явному включению направлений сессии.

---

## Tests / Проверки

These commands exercise source contracts and synthetic fixtures without launching SteamVR, Kinect or a phone. Run C++ tests from a Developer Shell. Some fixture runners require FFmpeg/ffprobe or a C++17 compiler.

Эти команды проверяют исходники и синтетические сценарии без запуска реального оборудования. Для C++-тестов используйте Developer Shell; некоторые тесты требуют FFmpeg/ffprobe.

```powershell
python -B tests/test_stereo_contract.py
python -B tests/test_adaptive_refresh_contract.py
python -B tests/test_driver_pose.py
python -B tests/test_joint_confidence_replay.py
python -B tests/test_codec_fixture.py
cargo test --locked --manifest-path .\vrfusion_ui\Cargo.toml
cargo test --locked --manifest-path .\vrfusion_overlay\Cargo.toml
```

See the [workflow](.github/workflows/ci.yml) and [diagnostics guide](docs/diagnostics.md) for additional Java/C++/Python tests and explicit hardware-only procedures. Avoid treating every test under `tests/` or every native fixture as an unattended safe command: some intentionally talk to a live driver or GPU.

Не запускайте все скрипты диагностики без разбора: некоторые предназначены для явной проверки реального драйвера или GPU. Не интерпретируйте успех синтетического теста как доказательство работы устройства.

## Documentation / Документация

| Guide | Scope / Назначение |
| --- | --- |
| [Local diagnostics](docs/diagnostics.md) | Read-only telemetry, troubleshooting, exact ownership and offline checks / локальная диагностика и ограничения показаний |
| [Rendered pose source evidence](docs/render_timing_evidence.md) | Explicit OpenVR timing/Present coincidence counts; no ATW or physical scanout claim / проверка источника позы, без применения ATW |
| [Native GPU encoder](tools/native_nvenc/README.md) | D3D11/NVENC protocol, modes, capability gates and fixture tests / нативный GPU-тракт |
| [Render cap](tools/render_cap/README.md) | Temporary recommendation lease and recovery / временный лимит рендера |
| [HDR10+](tools/hdr10plus/README.md), [Dolby Vision](tools/dolby_vision/README.md) | Experimental metadata and evidence limits / экспериментальные цветовые режимы |
| [Audio bridge](tools/pc_audio/README.md) | Explicit selected phone and Windows endpoint routing / аудиомост |
| [VRChat calibration](tools/vrchat/README.md) | Optional avatar-profile workflow and its limits / опциональная калибровка под аватар |
| [Seated preview](docs/seated_accessibility_preview.md), [sole contact](docs/sole_contact_preview.md), [twist axis](tools/diagnostics/fbt_twist_axis_cli.md) | Offline hypothetical calibration/math, not applied live / офлайн-расчёты, не меняющие трекинг |
| [SDR downscale contract](tools/native_nvenc/stereo_downscale_plan.md) | Offline geometry policy, not a live transport setting / офлайн-контракт масштабирования |

**Experimental scope:** the offline calibration previews, confidence replay, handoff policies, silhouette presentation contracts and SDR downscale reference are preparation and testable building blocks. Their existence does not imply a deployed live mode, automatic physical calibration, invisible device handoff, or verified performance improvement. The live transport is still fixed at 2160 × 1080.

**Границы экспериментов:** офлайн-предпросмотры калибровки, диагностический replay, политики передачи сессии, контракт силуэта и эталонное масштабирование SDR — проверяемые подготовительные модули, а не обещание готовых живых функций. Они не подтверждают автоматическую физическую калибровку, незаметное переключение устройств или ускорение реальной системы. Живой видеотранспорт пока фиксирован на 2160 × 1080.

## Repository layout / Структура

```text
app_src/              Java Android client, manifest and resources
driver_vrfusion/      C++ OpenVR driver, resources and bundled API headers
vrfusion_ui/          Rust Control Center
vrfusion_overlay/     Rust OpenVR overlay
tools/native_nvenc/   Native D3D11/NVENC encoder and fixtures
tools/hdr10plus/      Raw HDR10+ helper
tools/dolby_vision/   Experimental P8.1 serializer
tools/pc_audio/       Windows user-mode audio bridge
tools/render_cap/    Native watchdog helper
tools/diagnostics/   Offline diagnostic tools
tools/vrchat/        Explicit VRChat calibration aids
tests/               Unit, contract and fixture tests
docs/                Diagnostics and offline previews
sdk/                 Bundled Android SDK dependency files
platform-tools/      Android platform-tool dependencies
build/               Local build output (ignored; created as needed)
tools/release/       Release metadata and packaging
.github/             CI and issue templates
build_apk.ps1        Active APK builder (app_src/)
build_driver.ps1     Driver build/installation entry point
Start_VR_Session.ps1 Session coordinator
```

Historical prototypes have been removed from the current tree; their sources remain in Git history. The Python Control Center remains a fallback; the Rust application is the primary UI. Root launch scripts, settings helpers and matching runtime binaries retain their established paths for portable releases. Local settings, caches and temporary artifacts are ignored; keep them out of source commits.

Исторические прототипы удалены из актуального дерева; их исходники сохранены в истории Git. Python-панель остаётся резервной, основная панель написана на Rust. Корневые скрипты, вспомогательные модули и соответствующие исполняемые файлы сохраняют привычные пути для переносимых релизов. Локальные настройки, кэши и временные артефакты исключены из Git.

## License / Лицензия

VRFusion is licensed under the [MIT License](LICENSE). Third-party libraries, headers and tools retain their own licenses. For bug reports and contributions, see [Issues](https://github.com/MishkaTeva/VRFusion/issues) and [CONTRIBUTING.md](CONTRIBUTING.md).

VRFusion распространяется по [лицензии MIT](LICENSE). Сторонние библиотеки, заголовки и инструменты имеют собственные лицензии. Ошибки и предложения: [Issues](https://github.com/MishkaTeva/VRFusion/issues), правила участия — [CONTRIBUTING.md](CONTRIBUTING.md).

- [Exclusive primary admission (experimental)](docs/exclusive_primary.md): explicit Optics-tab or CLI stop/retire/start with an exact owned phone, SDR and no audio; Control Center waits for the owned retirement receipt or a deliberate manual check. No seamless hot-swap.

- Android: Settings → Interface → Language saves a local choice (phone language, English, or Russian) while idle, applied at the next opening. No active session is restarted; the existing Control Center language override remains supported.
- Android: Настройки → Интерфейс → Язык сохраняет локальный выбор (язык телефона, English или Русский) без активной сессии, применяемый при следующем открытии. Активная сессия не перезапускается; переопределение языка панелью ПК сохранено.

- PC Control Center: the local **Error reference** searches supported runtime codes by number, symbol or Russian/English label and can copy the fixed hint. It does not inspect logs, diagnose a current cause or send anything.
- PC Control Center: локальный **Справочник ошибок** ищет поддерживаемые коды по номеру, символу, русскому или английскому названию и копирует фиксированную подсказку. Не читает логи, не определяет текущую причину и ничего не отправляет.

- PC Control Center: optional 60-second VRAM pressure history in the Video card uses only fresh, owned Native GPU reports. Usage is relative to the current budget; shrink is relative to the baseline. Leaving the dashboard, losing focus, changing owner/route/epoch or stale evidence clears the local history. No extra GPU probes or export.
- PC Control Center: опциональная история давления VRAM за 60 секунд в блоке «Видео» использует только свежие отчёты текущей Native GPU-сессии. Занято — доля текущего бюджета, сжатие — относительно исходного. Смена владельца, маршрута, эпохи, выход с панели, потеря фокуса или устаревшие данные очищают историю. Без дополнительных запросов GPU и экспорта.

- PC device diagnostics: canceled ADB inventory queries retain their worker slot until actual completion; a stale result cannot populate a new device selection. Launcher subprocess output is bounded while streaming and a canceled render-cap watchdog cannot restore a successor's lease.
- Диагностика ПК: при отмене списка ADB новый запрос ждёт фактического завершения предыдущего; устаревшие результаты не подменяют выбранное устройство. Ограничены буферы вывода лаунчера, а старый render-cap watchdog не может восстановить настройки новой сессии.
- Android: direct AVC/HEVC input is admitted only within the original monotonic deadline; thermal recovery requires fresh evidence from a sensor that contributed to a held warning. Focus-chart eyes use identical integer-pixel rectangles; no density-dependent bitmap rescaling. Companion polling and overlay pointer presentation preserve their existing lease/receipt expiry and require neutral after a discontinuity.
- Android: прямой ввод AVC/HEVC проверяется до конца исходного срока; охлаждение подтверждает датчик, вызвавший удерживаемое предупреждение. Фокусировочная таблица рисуется в одинаковых целочисленных областях без повторного масштабирования по DPI. Указатель Companion и VR-меню не продлевают устаревший результат; после разрыва требуется нейтральное состояние.
- Performance: native PCM queue/serialization and NVENC latency statistics avoid allocations in measured synthetic hot loops; software radar/floor compositing preserves exact pixels apart from corrected glyphs. Release ZIP validation and packaging stream bounded chunks and verify the same included bytes; all improvements preserve the existing protocols. Synthetic measurements are not live FPS, latency or visual-quality claims.
- Производительность: синтетические проверки подтвердили отсутствие аллокаций в горячих циклах очереди PCM, сериализации и статистики NVENC; программный рендер радара и пола сохраняет пиксели кроме исправленных букв. Упаковка/проверка ZIP читает ограниченные порции и проверяет те же включённые байты. Протоколы не меняются; синтетические измерения не подтверждают реальный FPS или задержку.
- Experimental Kinect driver guards `opt_in_foot_lock_v1` and `opt_in_throw_velocity_history_v1` are both off unless explicitly enabled in the driver settings; they use measured/confidence-checked evidence for soft foot lock and release velocity. Recenter, floor, epoch, loss and seated transitions invalidate state. Synthetic tests and DLL build only; physical calibration, SteamVR/VRChat behavior and thresholds remain unverified.
- Экспериментальные защитные режимы драйвера Kinect `opt_in_foot_lock_v1` и `opt_in_throw_velocity_history_v1` по умолчанию выключены. При явном включении используют проверенные измерения для мягкой фиксации стоп и скорости отпускания. Смена пола, эпохи, потеря трекинга, центрирование и сидячий режим сбрасывают состояние. Проверены синтетические тесты и сборка DLL, не реальная калибровка и поведение в SteamVR/VRChat.
- Experimental native pressure bitrate reduction is CLI-only, default off and one-way for eligible SDR CBR TCP sessions; local IDR send confirmation is not decoder ACK. No automatic launcher or phone control. See the [native encoder notes](tools/native_nvenc/README.md).
- Экспериментальное снижение битрейта при подтверждённом давлении на TCP — только CLI, по умолчанию выключено, однократное для подходящего SDR CBR-сеанса. Подтверждение локальной отправки IDR не является ACK декодера. См. [описание нативного кодировщика](tools/native_nvenc/README.md).

- Experimental `opt_in_torso_confidence_v1` is off by default. When explicitly enabled it uses fresh tracked torso samples for a guarded local spine-length reference and confidence transitions, yields to configured placement and the chair-sit path, and invalidates history on changes of body/epoch or reference. These thresholds are experimental; synthetic fixtures cannot establish physical tracking accuracy.
- Экспериментальный `opt_in_torso_confidence_v1` по умолчанию выключен. При явном включении использует свежие отслеженные точки корпуса для локального эталона длины и переходов уверенности, уступает заданному размещению и режиму chair-sit, сбрасывает историю при смене тела, эпохи или системы отсчёта. Пороги экспериментальны; синтетические проверки не подтверждают физическую точность.
- Companion phone setup scrolls independently; a connected, authorized pointer gets the available pad space while Stop remains visible. The transition does not add pointer authority. Muting retires the prior local playback buffer and a new authorization epoch can retry after contention; this does not recall audio already entered by native code.
- В режиме телефона-указки форма подключения прокручивается отдельно, доступная указке область увеличивается после подтверждённого подключения, а Stop остаётся видимой. Переход не даёт новых прав указателю. Отключение звука завершает старый буфер, новое разрешение сбрасывает исчерпанное ожидание свободного аудиотрека; уже переданные в нативный код данные отозвать нельзя.
