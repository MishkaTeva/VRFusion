# Local diagnostics / Локальная диагностика

[English](#english) · [Русский](#русский) · [Offline commands / Офлайн-команды](#offline-commands--офлайн-команды)

## English

These controls describe the **matching source checkout**, not necessarily the latest released or installed binaries. Build the matching components as described in the [README](../README.md). A successful build, synthetic fixture or reported capability is not proof of actual hardware behavior. Unknown means the relevant evidence is missing, stale or inconclusive; it is not automatically a failure.

**P4/S5 offline head-turn model (not a user control):** `physical_yaw_turn_preview.h` estimates signed net head yaw relative to an explicitly confirmed physical basis for an opted-in wired profile. It requires independently bounded physical yaw, rate and drift, exact lifetime ownership, fresh intervals and a new confirmation after loss. Software recenter is deliberately not an input; missing or changed physical evidence retires the result. The estimate does not measure cable twist, tension or safety, and is not connected to live tracking, overlay warnings or settings. Synthetic tests include ±1080° and reversal, clock rollback, stale samples and conflicting duplicates.

The existing Android local phone yaw estimate is separate from the offline physical-basis model. Its one-time manual zero now expires after five minutes even if the data remains fresh. The display also respects the shorter individual sample deadline. No measured drift or cable-twist accuracy is implied.

**H2 decoder ACK contract (offline, OFF):** Java and C++ share a deterministic acceptance fixture for one attempt and decoder lifetime. Only the exact latest accepted visible buffer ordinal can consume a one-time display grant, and delayed outputs do not renew or create a grant. The test model does not establish an authenticated peer, network format, MediaCodec ordinal mapping, or atomic real buffer ownership. No live H2 connection or resolution change is enabled.

**E4 depth quality:** the Room/Floor card shows the 3×3 camera-image grid independently of legacy left/center/right coverage. The amber edge marks come from the driver's reported edge bits, not an inferred per-cell failure or safe-space classifier. Stale or invalid evidence is unavailable, rather than a zero-valued grid. No optical cause is inferred and nothing is adjusted automatically.

### Windows Control Center

| Where / action | What it can tell you (and cannot) |
| --- | --- |
| Overview → **Start troubleshooting** | A supported, correlated failure code from the owned Start operation, with an observed condition and a suggested check. Not every failure has a code; the card does not diagnose every possible cause or retry automatically. |
| Sidebar → **Local ports** → **Read local sockets** | One local IPv4/IPv6 snapshot of fixed VRFusion UDP endpoints and TCP listeners; expires after 30 s from the request, even during reading. Wait for the previous worker to finish before reading again; preview/close revokes late results. Presence does not establish a conflict or owner, and absence does not guarantee availability. No socket binding or network test. |
| Sidebar → **Firewall profiles** → **Read firewall profiles** | Active Domain/Private/Public profiles, local firewall setting, default inbound action and block-all-inbound setting. Effective group policy may differ; no rules, selected interface or phone reachability are checked. Snapshot expires 30 s from request; a previous unfinished read must finish before another starts. No firewall changes. |
| Sidebar → **Copy diagnostic JSON** / **PC history (60 s)** → **Copy PC history** | Deliberate copy of sanitized observations. History is optional, in-memory and scoped to the current owned session. Its 60-second chart displays only retained frame-publication observations as distinct native/FFmpeg markers at their PC receipt times, with missing values left blank. It is not game, encoder or headset FPS. Owner/route changes clear history. No automatic upload; copy only when you choose. |
| Controller → **Physical stick diagnostics** → **Games closed: measure left stick** / **Games closed: measure right stick** | Stop the stream and close games first; SteamVR may still forward gamepad input. A fresh confirmed driver slot and idle stream are required. Follow the center (at least 2 s), edge and two slow circular-sweep instructions. The result is a hypothetical local correction, not an applied/saved calibration or a physical device identity. |
| Kinect & floor → **Kinect SDK diagnostics** → **Refresh diagnostics** | Read-only current SDK phase/frame/body counters (up to 2 s freshness), without starting Kinect or reading images. Empty or missing frames alone do not prove a sensor fault. |
| Kinect & floor → **Kinect USB topology (PnP)** → **Read USB topology** | Manual read-only Windows PnP metadata, available in the focused tab when Control Center observes an idle state. Shows recognized Kinect v1 USB camera-function counts (not SDK sensor count), PnP problem count and, for exactly two functions with consistent paths, shared nearest/upstream hub or shared/different controllers. Incomplete or ambiguous evidence is Unknown. PnP devnodes advertising the exact ADB-compatible ID are not phones; the selected phone topology remains Unknown. The snapshot expires 30 s from request; leaving the eligible state discards it, and an unfinished read must finish before another starts. No Kinect/ADB startup, system changes, raw identifiers or export; no proof of bandwidth, load or fault cause. |
| Kinect & floor → **VRChat: historical FBT binding audit** → **Analyze selected file** | Manually paste an exact absolute local drive-letter path, without quotes, to one closed UTF-8 log (≤32 MiB). The path is hidden; a busy log needs a closed local copy. Fixed historical role results use an empirical mapping, not a stable VRChat API, current trackers or placement accuracy. No file discovery, calibration application or export. |
| Audio controls → **Capture-clock evidence at next Start** | First verify the exact selected ADB phone and PC playback endpoint, with phone microphone disabled. The separate one-shot consent lasts up to 30 s while that selection remains confirmed and is not saved. It does not start audio separately. During a matching session the local packet counters describe positive-delta pairs, unusable and no-delta/baseline observations, not audible playback, clock precision, drift, rate or latency. No audio recording. See the [audio prerequisites](../tools/pc_audio/README.md). |
| Headset, video & audio → **Phone mount: schematic preview** | Open a temporary synthetic preview while the window is focused and no active/uncertain session is observed. Local pitch ±10° maps phone −Z into head-local coordinates (not a world horizon); relative disparity ±15 synthetic source px splits as −d/2 left and +d/2 right from a zero base. Markers are exaggerated for readability, not display pixels. The two sliders are independent and never change real optics, tracking, profiles or device settings. Closing, route/tab/focus loss or an observed session clears the draft. |

### Android playback output

In the phone settings under Playback, **Check playback output** reads the Android route type of the exact already-playing AudioTrack. The bounded one-shot result expires 3 seconds after the request and is discarded on mute, stop, owner change, loss of foreground/visibility or playback expiry. A stalled vendor read cannot start a second concurrent read. The category (speaker, earpiece, wired, Bluetooth, USB, HDMI, other or unknown) is not sound-level or audible-output proof. No audio devices are activated, no route switched, and no device names, addresses or identifiers are read or exported. An explicit Copy action while the result is still current transfers only its fixed category to the existing manual PC Android-report paste panel; the PC treats this as a historical report, not a fresh route or audible output proof. The optional Remember playback level switch is off by default; only the chosen local attenuation (0–100%) is saved for the next process start, never local/remote mute latches or microphone state. Switching it off removes the saved gain and does not change the current gain.

### Kinect selection troubleshooting

- In **Kinect & floor → Kinect selection**, `Kinect 1`, `Kinect 2`, … are session-local aliases for the current inventory, sorted by opaque SDK connection ID rather than SDK enumeration order. They are not hardware serial numbers, port labels or persisted physical identities; an inventory change can invalidate a pending choice and change the aliases. Raw IDs are not exposed. A current driver reports a bounded SDK status category per alias (initializing, insufficient USB bandwidth, disconnected, not ready, not powered, busy, not genuine, unsupported, or unknown). The category comes from the same existing metadata-only NuiStatus call, not a measured USB rate or diagnosis of hardware failure. After a selection commits, unselected rows retain the last inventory observation rather than continuously monitoring those devices. Older drivers retain V1 ready/unavailable; only Ready permits selection.
- Only an initial complete inventory containing exactly one `READY` sensor initializes automatically. With multiple sensors (even if only one is ready), the selector remains `WAITING`; choose an available sensor and **Confirm selection**. A queued choice is not successful initialization. Once committed, selection cannot be switched or retried in that provider lifetime. If one sensor is known not to work, stop SteamVR before physically disconnecting it; restart with the intended sensor connected and check the new list.
- `ACTIVE` means the selected sensor has initialized, not that full-body tracking is working. In **Kinect SDK diagnostics**, corroborate acquisition/frame and accepted-body observations with the freshness of the FBT mask; increasing frame or empty counters alone do not prove a tracked body. Read-only SDK phase/status/age/error categories can indicate where observation stopped, not why a call stalled, and PnP metadata does not prove a USB fault. These diagnostics do not start a sensor, read images, or identify its physical port.

### Android Settings

- **Resting gyroscope observation** → **Measure at rest**. With the visible settings window focused and tracking/video idle, rest the phone on a stable surface for up to 3 s. The mean calibrated gyro output and paired motion statistics are advisory. Slow constant yaw can resemble residual gyro output; this is not true bias, optical or tracking calibration. Nothing is applied or saved.
- **Local magnetic field** → **Measure magnetic field**. Keep the phone still, then compare the observed mean magnitude and range near the mount and away from electronics. The explicit local measurement needs a visible focused, unlocked idle settings window; it uses only the calibrated, non-wakeup Android magnetic-field sensor for up to 3 s and rejects missing, stale or unreliable evidence. The reported accuracy is Android metadata, not calibration or an interference detector. No raw vectors, heading, location, correction, tracking or storage; the historical result is cleared on scope loss.
- **Phone yaw-turn estimate** → **Cable checked: zero yaw estimate**. Requires the current selected video session. Check the actual cable yourself, then explicitly establish a reference. A lost or ambiguous observation becomes unknown; check the cable and zero again. This is phone yaw, not physical cable twist or Kinect direction, and is not a safety indicator.
- **Video output interruption notice** and **Dim display after quiet rotation** are optional local display aids, off by default for the screen. A software output interruption does not identify its cause or prove physical display output; 45 s of observed quiet rotation does not prove the headset is off-head. Touch or movement restores brightness. Neither is a safety alert or changes tracking/audio.

## Русский

**E4 — качество глубины:** сетка 3×3 в карточке комнаты/пола показывает покрытие в координатах изображения камеры независимо от старых трёх значений. Янтарным отмечено примыкание к краю, отмеченному драйвером, а не диагноз конкретной ячейки. Недействительные и устаревшие данные не заменяются нулями; пустые зоны не доказывают безопасность. Система ничего не регулирует автоматически.

**P4/S5 — офлайн-модель поворота головы:** требуется явно подтверждённый физический базис, отдельное подтверждение проводного профиля, проверяемые границы скорости и дрейфа, свежие измерения. При потере данных результат сбрасывается до нового подтверждения. Программный RECENTER не является входом. Это не измерение кабеля, не предупреждение о его натяжении и не функция, подключённая к живому трекингу.

Действующая локальная оценка поворотов телефона Android отделена от этой офлайн-модели. Одно ручное обнуление действует не более пяти минут, даже при свежих данных, и отображение учитывает более короткий срок актуальности отдельного замера. Это не доказательство точности угла или скручивания кабеля.

**H2 ACK декодера (офлайн, выключено):** общие тесты Java/C++ проверяют попытку и срок жизни декодера. Только точный последний принятый ordinal видимого буфера разрешает один показ. Задержанные кадры не продлевают разрешение и не создают новое. Реальная аутентификация, транспорт, сопоставление MediaCodec с ordinal и атомарное владение буфером остаются отдельными задачами; живое уменьшение разрешения не включено.

Эти функции относятся к **совместимым исходникам одной ревизии**, а не обязательно к последнему релизу или уже установленным приложениям. Сборка описана в [README](../README.md). Успешная сборка, синтетический тест и заявленная возможность не доказывают работу реального оборудования. «Неизвестно» означает отсутствие свежего однозначного свидетельства, а не обязательно неисправность.

### Windows Control Center

| Где / действие | Что показывает (и чего не доказывает) |
| --- | --- |
| Обзор → **Диагностика запуска** | Поддерживаемый подтверждённый код сбоя управляемого запуска, наблюдаемое условие и предлагаемая проверка. Не все сбои имеют код; диагноз всех возможных причин и автоматический повтор не предусмотрены. |
| Боковая панель → **Локальные порты** → **Проверить локальные сокеты** | Разовый IPv4/IPv6-снимок фиксированных UDP-сокетов и TCP-слушателей VRFusion; истекает через 30 с от запроса даже во время чтения. Повтор только после завершения предыдущего worker; предпросмотр/закрытие отзывают поздний результат. Наличие не доказывает конфликт или владельца, отсутствие не гарантирует доступность. Без привязки сокетов и сетевого теста. |
| Боковая панель → **Профили Firewall** → **Проверить профили** | Активные доменный/частный/общедоступный профили, локальная настройка Firewall, политика входящих по умолчанию и блокировка всех входящих. Эффективная групповая политика может отличаться. Правила, интерфейс телефона и доступность сети не проверяются; снимок истекает через 30 с от запроса. Следующий запрос возможен только после завершения предыдущего. Настройки не меняются. |
| Боковая панель → **Копировать JSON** / **История ПК (60 с)** → **Копировать историю ПК** | Явное копирование очищенных наблюдений. История опциональна, хранится в памяти текущей управляемой сессии. График за 60 секунд показывает отдельные точки публикации кадров по времени получения наблюдения на ПК; пропуски не заполняются. Это не FPS игры, энкодера или шлема; смена владельца/маршрута очищает её. Автоматической отправки нет. |
| Контроллер → **Диагностика физических стиков** → **Игры закрыты: левый стик** / **Игры закрыты: правый стик** | Остановите стрим и закройте игры: драйвер SteamVR всё ещё может передавать ввод. Нужен свежий подтверждённый слот и неактивный стрим. Следуйте этапам центра (не менее 2 с), выхода к краю и двух медленных кругов. Это гипотетический локальный результат, не сохранённая калибровка и не идентификатор устройства. |
| Kinect и пол → **Диагностика Kinect SDK** → **Обновить диагностику** | Разовые актуальные (до 2 с) счётчики фаз SDK, кадров и выбора тела. Не запускает Kinect и не читает изображения. Пустые или пропущенные кадры сами по себе не доказывают поломку сенсора. |
| Kinect и пол → **USB-топология Kinect (PnP)** → **Проверить USB-топологию** | Разовое чтение метаданных Windows PnP в активной вкладке при наблюдаемом Control Center простое. Число известных USB-функций камеры Kinect v1 (не число сенсоров SDK), число функций с проблемой PnP и для ровно двух функций с согласованными цепочками — общий ближайший/вышестоящий хаб либо общий/разные контроллеры. При неполных или неоднозначных данных — «Неизвестно». Число узлов PnP с объявленным точным ADB-совместимым ID не равно числу телефонов; топология выбранного телефона неизвестна. Снимок истекает через 30 с от запроса; потеря допустимого состояния скрывает его, предыдущий запрос должен завершиться до нового. Без запуска Kinect/ADB, изменения системы, исходных идентификаторов и экспорта; не доказывает пропускную способность, нагрузку или причину ошибки. |
| Kinect и пол → **VRChat: история привязки FBT** → **Анализировать выбранный файл** | Вручную вставьте точный абсолютный путь с буквой диска без кавычек к одному закрытому локальному UTF-8-логу (≤32 МиБ). Путь скрыт; для занятого лога выберите закрытую локальную копию. Схема исторических ролей эмпирическая, не стабильный API VRChat, не текущие трекеры и не доказательство точности размещения. Без поиска файлов, применения калибровки и экспорта. |
| Настройки звука → **Диагностика часов захвата звука при следующем запуске** | Нужен точно подтверждённый ADB-телефон, выбранный источник звука ПК и выключенный микрофон телефона. Разовое согласие действует до 30 с при подтверждённом выборе, не сохраняется и отдельно звук не запускает. Счётчики пакетов текущего моста (положительные приращения, непригодные и начальные/без приращения) не измеряют слышимый звук, точность часов, дрейф, частоту или задержку. Записи звука нет. См. [условия запуска звука](../tools/pc_audio/README.md). |
| Шлем, видео и звук → **Установка телефона: черновой предпросмотр** | Явно откройте временную схему в сфокусированном окне при отсутствии наблюдаемой или неопределённой активной сессии. Локальный наклон ±10° отображает −Z телефона в локальных осях головы (не мировой горизонт), а относительная разница ±15 условных пикселей источника делится на −d/2 слева и +d/2 справа от нуля. Смещения меток увеличены для наглядности, не в экранных пикселях. Независимые ползунки не меняют оптику, трекинг, профили или настройки. Закрытие, смена маршрута/вкладки, потеря фокуса или обнаруженная активная сессия очищают черновик. |

### Аудиовыход Android

В настройках телефона, в разделе воспроизведения, кнопка **Проверить аудиовыход** считывает тип маршрута Android только у уже воспроизводящего AudioTrack. Разовый снимок действует три секунды от запроса и сбрасывается при выключении звука, остановке, смене владельца, потере видимости или актуальности воспроизведения. Если вызов завис, второй параллельный запрос не начинается. Категория (динамик, разговорный динамик, проводной выход, Bluetooth, USB, HDMI, другой или неизвестный) не подтверждает слышимость. Устройства не активируются, маршрут не переключается, имена, адреса и идентификаторы не считываются и не экспортируются. Явное копирование актуального снимка передаёт только фиксированную категорию для ручной вставки отчёта Android в ПК; это исторический отчёт, а не свежая проверка маршрута или слышимости. Опция «Запоминать громкость воспроизведения» по умолчанию выключена. Сохраняется лишь локальный уровень 0–100% для следующего запуска процесса, не состояние mute и не микрофон. Выключение удаляет сохранённый уровень, но не меняет текущий.

### Диагностика выбора Kinect

- В разделе **Kinect и пол → Выбор Kinect** подписи `Kinect 1`, `Kinect 2`, … — временные номера текущего списка в рамках сессии, отсортированные по непрозрачному ID подключения SDK, а не по порядку перечисления SDK. Это не серийные номера, не подписи портов и не сохраняемые идентификаторы физических устройств. Изменение списка может отменить незавершённый выбор и изменить номера. Исходные ID не выводятся. Новый драйвер показывает категорию последнего наблюдения NuiStatus SDK для каждого слота (например, недостаточная пропускная способность USB или отсутствие питания), не измеряет скорость USB и не устанавливает причину неисправности. После фиксации выбора остальные строки сохраняют последнее наблюдение, а не показывают непрерывный мониторинг. Старый драйвер возвращает только готовность/недоступность; выбрать можно лишь READY.
- Автоматическая инициализация происходит только при первом наблюдении, если список полный и в нём ровно один датчик `READY`. При нескольких датчиках (даже если готов только один) состояние `WAITING`: выберите доступный датчик и нажмите **Подтвердить выбор**. Постановка выбора в очередь ещё не означает успешной инициализации. После фиксации выбор и повторная попытка недоступны до нового запуска провайдера. Если известно, что один датчик не работает, остановите SteamVR перед его физическим отключением; заново запустите SteamVR с нужным датчиком и проверьте список.
- `ACTIVE` означает инициализацию выбранного датчика, а не работающий FBT. Сопоставьте в **Диагностике Kinect SDK** получение кадров и наблюдения принятых тел со свежестью маски FBT; рост счётчиков кадров или пустых кадров сам по себе не доказывает трекинг тела. Категории фаз/состояния/возраста/ошибок SDK показывают, где прекратилось наблюдение, но не причину зависания вызова; метаданные PnP не доказывают неисправность USB. Эти средства доступны только для чтения, не запускают датчик, не читают изображения и не определяют его физический порт.

### Настройки Android

- **Наблюдение гироскопа в покое** → **Измерить в покое**. В видимом сфокусированном окне настроек и при неактивных трекинге и видео положите телефон на устойчивую поверхность и запустите измерение до 3 с. Средние значения калиброванного датчика и статистика парных измерений справочные. Медленное постоянное вращение по yaw может выглядеть как остаточный сигнал, это не истинное смещение гироскопа и не калибровка. Ничего не применяется и не сохраняется.
- **Магнитное поле рядом с телефоном** → **Измерить магнитное поле**. Держите телефон неподвижно, сравните средний модуль и разброс в креплении и вдали от электроники. Явный локальный замер до 3 с использует стандартный непробуждающий магнитный датчик только в видимом сфокусированном, разблокированном окне при неактивном трекинге и видео. Точность — метаданные Android, не доказательство помех или калибровки. Нет передачи векторов, курса, местоположения, коррекции или хранения; при выходе из области действия результат сбрасывается.
- **Оценка поворотов телефона** → **Кабель проверен: обнулить оценку**. Нужен текущий выбранный видеопоток. Сначала сами проверьте кабель, затем явно задайте ноль. После потери или неоднозначности снова проверьте кабель и обнулите. Поворот телефона не равен физическому скручиванию кабеля или направлению на Kinect; это не сигнал безопасности.
- **Уведомление о прерывании видео** и **Затемнять экран при неподвижности** — опциональные локальные средства отображения, по умолчанию выключены для экрана. Отсутствие свежего программного вывода не объясняет причину и не подтверждает физический вывод; 45 с наблюдаемой неподвижности не доказывают, что шлем снят. Касание или движение восстанавливает яркость. Это не сигналы безопасности, трекинг и звук не меняются.

## Offline commands / Офлайн-команды

**J5 existing portable ZIP / проверка готового ZIP.** Without creating or extracting an archive, pass the independently trusted ZIP and staging-manifest SHA-256 values:

```powershell
python tools/release/package_pc.py --verify-pc-archive <portable-zip> --archive-stage-manifest <pc-manifest.json> --expected-archive-sha256 <zip-sha256> --expected-stage-manifest-sha256 <manifest-sha256>
```

The verifier checks exact canonical payload names, member metadata, bytes, stage x64 binaries and current source allowlist, then rechecks both pins and source inputs. It does not certify the commit that built the binaries, or protect against changes after the check. It never writes or extracts files. / Проверка сверяет точный состав, метаданные и байты ZIP с указанными хешами, x64-бинарниками и текущим allowlist. Это не доказательство происхождения бинарников или неизменности после проверки; архив не создаётся и не распаковывается.

Run from the repository root / Запускайте из корня репозитория:

```text
python -B tools/diagnostics/run_pose_replay.py
python -B tools/diagnostics/codec_fixture.py --codec both
python -B tools/diagnostics/codec_fixture.py --codec hevc10
python -B tools/diagnostics/annexb_fixture.py --codec hevc --size 1280x640 --rate 120 --seconds 2
python -B tests/test_neck_offset_cli.py
python -B tests/test_sender_timing.py
python -B tools/diagnostics/sender_scenario.py --scenario all
```

- **Pose replay:** C++17 compiler required (Windows: Visual Studio Developer Shell). Compiles a fixed synthetic pose fixture in a temporary directory, runs it twice and requires identical JSON output. Not a recording, real sensor measurement, latency or accuracy benchmark. / Нужен C++17; фиксированный синтетический прогон во временном каталоге, два побайтно одинаковых результата JSON. Это не запись реальных датчиков и не замер задержки или точности.
- **CPU codec fixture:** trusted local FFmpeg and ffprobe with software H.264/HEVC encoders. Generates five small 128×64 SDR YUV420 frames, encodes, probes and CPU-decodes them; validates metadata and sample values. Exit 0: all selected cases pass; 1: codec non-pass; 2: preflight failure. No GPU, Android decoder, HDR or physical display test. / Нужны доверенные локальные FFmpeg и ffprobe с программными кодерами. Пять синтетических SDR-кадров 128×64: проверка метаданных и значений после CPU-декодирования. Код 0 — все выбранные проверки прошли, 1 — не пройдены, 2 — ошибка предварительной проверки. GPU, Android, HDR и экран не тестируются.
- **Opt-in Main10 CPU fixture:** `--codec hevc10` generates actual 10-bit limited-range BT.709 SDR `yuv420p10le` samples (including nonzero low-order bits), losslessly encodes HEVC Main 10 via local libx265 and CPU-decodes every sample with zero tolerance. Exact profile, pixel format, tags, extent and order must match; an 8-bit conversion fails. Default `both` remains the two existing SDR8 cases. A passing result is software-only, not HDR, phone decoder, display, GPU or throughput evidence. / `--codec hevc10` отдельно проверяет настоящие 10-битные SDR-кадры BT.709 с непустыми младшими битами: локальный libx265 без потерь, точный профиль Main 10, формат, метаданные и каждый декодированный отсчёт без допуска. `both` по-прежнему проверяет только два 8-битных режима. Это программная проверка, не HDR, телефон, экран, GPU или FPS.
- **CPU closed-GOP Annex-B fixture:** trusted local FFmpeg/ffprobe with `libx264` or `libx265`. `--codec h264|hevc`, `--size 128x64|320x160|640x320|1280x640`, `--rate 60|90|120`, `--seconds 1…6` (integer) select a generated SDR BT.709 pattern; at most 720 frames, 1 MiB encoded data and 256 KiB probe output. The nominal GOP intervals are 15/23/30 frames respectively, with one access-unit delimiter and one picture slice per access unit, repeated parameter sets before each literal IDR, and no B-frames. CPU decoding checks count and frame metadata; JSON reports structural evidence and nominal source/pacing values, not actual playback FPS or network timing. Optional `--output` writes verified elementary-stream bytes to a new local file without overwriting existing files (requires filesystem hard-link support). Exit 0: PASS; 1: non-pass/unavailable; 2: invalid CLI arguments. No GPU, Android decoder, HDR or physical display test. / Нужны доверенные локальные FFmpeg/ffprobe с `libx264` или `libx265`. Допустимы указанные выше размеры, частоты и целая длительность 1–6 с: не более 720 синтетических SDR-кадров BT.709, 1 МиБ потока и 256 КиБ результатов ffprobe. Номинальные закрытые GOP для 60/90/120 кадров/с — 15/23/30 кадров; один разделитель блока доступа и один срез изображения на блок, повтор параметров перед каждым IDR, без B-кадров. CPU-декодирование проверяет число кадров и метаданные. JSON содержит структурные данные и номинальную частоту/интервал, а не фактический FPS или сетевые задержки. `--output` опционально сохраняет проверенный поток в новый локальный файл без перезаписи (нужна поддержка жёстких ссылок). Код 0 — успех, 1 — не пройдено/недоступно, 2 — неверные аргументы CLI. GPU, Android-декодер, HDR и экран не тестируются.
- **Ordinary Android decoder output ordering:** each decoder instance remembers the PTS of its last successful Surface submission, not the most recently dequeued frame. Duplicate or older displayable output buffers are returned without rendering, including after a legacy flush where input PTS stays monotonic. `Video sample` reports `stalePtsDropped` separately from within-drain `coalesced`; `decodedReady` still includes decoded displayable buffers and `submitted` means a successful Surface submission, not physical scanout. New decoder lifetimes start with a fresh fence. This does not change the existing diagnostic wire format or H2 ACK path.
- **Legacy HEVC startup log:** ordinary `OMX.qcom.video.decoder.hevc` only (not explicit HDR10+/Dolby Vision). The existing first non-empty video sample reports a local-only bounded observation of at most eight complete access units: accepted/skipped/queued/too-large, actual first/retry dequeue counts and wait totals/maxima, timeout ordinal and whether it preceded observed ready output. Relative timings are microseconds, capped at 2,000,000; `-1` means unobserved/invalid timing (timeout ordinal 0 means no observed timeout, `startupTimeoutBeforeReady=-1` means none). `startupIncompleteAu` is the 1-based accepted AU ordinal still unfinished if the existing sample ends during input admission (0 means none); zero timeout in that partial sample is not success. Format events before the first accepted complete AU are unobserved. Format-change, ready and Surface submission times are separate; they are not physical FPS. The observer stops at AU 9 or the first sample, and is discarded on retired peer/decoder. No new waits, codec policy, network export, frame bytes, raw PTS, or addresses. / Только обычный `OMX.qcom.video.decoder.hevc` (не явный HDR10+/Dolby Vision). В первом непустом сэмпле локального журнала: не более восьми полных AU, реальные попытки получения входного буфера, ожидание и порядковый номер тайм-аута. Время относительно первого AU (кроме старта до первого AU), в мкс, максимум 2 000 000; `-1` — неизвестно. `startupIncompleteAu` — номер незавершённого принятого AU (0 — нет); нулевой счётчик тайм-аутов такого сэмпла не означает успех. События формата до первого принятого полного AU не наблюдаются. Смена формата, готовый вывод и отправка на Surface различаются; это не физический FPS. Наблюдение одноразовое, без новых ожиданий, изменения декодирования, отправки в сеть или сохранения данных кадров.
- **Synthetic test sender timing:** `tools/diagnostics/sender_timing.py` is an opt-in helper for an already-authorized test harness, not a network tool or a production sender modification. Five fixed measured phases separate control connect/send/reply and video connect/sendall; three caller-recorded observations separate scheduled wake overshoot, pre-send deadline lateness and successful send-end intervals. One host clock (`time.perf_counter_ns`); completion-bucket windows are 2 s, at most eight, 4096 samples per metric per window. Counts, duration total/max in ns and timeout/error/interruption counts only. Invalid clock hides all timing windows; truncation/drop count explicitly marks omitted observations, and first timeout stage is independent of valid timing. No addresses, raw timestamps, payload, network access, new waits, retries or latency/throughput inference. / Модуль для уже разрешённого синтетического теста, не меняет отправитель и сеть. Раздельные замеры управляющего соединения/записи/ответа, видеосоединения/записи, опоздания пробуждения/отправки и интервалов завершения записей. Максимум восемь окон по 2 с и 4096 измерений на метрику. Только агрегаты в нс и счётчики; при неверных часах замеры скрываются, усечение явно обозначено. Этап первого тайм-аута сохраняется независимо. Это не задержка доставки, сетевой диагноз или FPS.

Example inside an existing test sender, replacing only the corresponding calls (the helper has no sockets of its own) / Пример внутри существующего тестового отправителя:

```python
from time import perf_counter_ns
from tools.diagnostics.sender_timing import SenderTiming

timing = SenderTiming()
# Wrap existing connect, send and receive operations separately; the original
# return/exception is preserved. Use the same host clock for the scheduler.
# timing.measure("renew_connect", connect_control)
# timing.measure("renew_send", send_control)
# timing.measure("renew_recv", read_complete_reply)
# timing.measure("video_connect", connect_video)
# After an actual scheduled sleep only:
# wake = perf_counter_ns()
# timing.note("scheduled_wake_overshoot", max(0, wake - deadline), wake)
# Before an existing sendall, with the original deadline:
# before = perf_counter_ns()
# timing.note("pre_send_lateness", max(0, before - deadline), before)
# timing.measure("video_sendall", send_existing_au)
# end = perf_counter_ns()
# if previous_successful_end is not None:
#     timing.note("send_end_interval", end - previous_successful_end, end)
# previous_successful_end = end
# Read timing.summary() even on failure; no exception text is captured.
```

The test helper runs 15 deterministic unit tests with fake clocks/operations (no sockets). For real sender tests, a successful `sendall` is host-buffer acceptance, not proof of receiver output. Keep receiver logs scoped to their own clock and do not subtract host/phone timestamps. / 15 детерминированных тестов, без сокетов. Успешный `sendall` не доказывает вывод кадра на телефоне; нельзя вычитать показания разных часов.
- **Fixed synthetic sender scenarios:** `python -B tools/diagnostics/sender_scenario.py --scenario all` (or `baseline`, `slow-connect`, `late-renew`, `slow-video`, `wake-jitter`, `renew-timeout`, `video-timeout`) runs six deliberately sparse abstract writes on a fake monotonic clock. The fixed absolute deadlines are an attribution fixture, not a recommended pacing policy. JSON v1 separates completed and aborted schedules, attempted/successful writes, renewals and full/partial 2-second fake-clock coverage; a failed write never creates a successful send-end interval. A duration crossing a boundary is charged to its completion window. Independent literal tests check every preset (`python -B tests/test_sender_scenario.py`). No endpoints, bytes, actual sleeps, receiver, decoded AU tail, delivery latency or FPS are modeled. / Фиксированные сценарии на условных часах: шесть редких абстрактных записей, раздельные ожидания соединения, ответа обновления lease, записи и пробуждения. Вывод различает завершённые и прерванные сценарии, полные и частичные окна, попытки и успешные записи; при ошибке не выдумывается успешный интервал. Это не реальная сеть, видео, задержка доставки, FPS или рекомендация по алгоритму отправки.
- **Neck offset CLI test:** builds a temporary C++17 executable and tests independent synthetic markers. A skip because the compiler is missing is not a pass; no reusable binary or applied calibration is produced. / Тест временно собирает C++17-программу и проверяет независимые синтетические метки. Пропуск без компилятора не считается успехом; постоянный бинарник и применённая калибровка не создаются.

### Explicit neck-offset model / Явная модель смещения шеи

For independently measured eye/torso markers only. To build a local executable from source, use these commands (not the test above). / Только для независимо измеренных меток глаз и торса. Для отдельного локального бинарника соберите исходник (не используйте тест выше как сборщик):

Windows, x64 Visual Studio Developer **Command Prompt (cmd.exe)**:

```bat
cl /nologo /W4 /WX /EHsc /std:c++17 /utf-8 /O2 tools\diagnostics\neck_offset_cli.cpp /Fe:neck_offset_cli.exe
neck_offset_cli.exe --independent-marker-model < explicit-input.txt
```

Linux, with g++:

```bash
g++ -std=c++17 -Wall -Wextra -Werror -pedantic -O2 tools/diagnostics/neck_offset_cli.cpp -o neck_offset_cli
./neck_offset_cli --independent-marker-model < explicit-input.txt
```

`explicit-input.txt` begins with the exact line `VRFUSION_NECK_FIT_V1`, followed by 8–256 terminated ASCII rows, one space between fields, LF or CRLF and EOF after the last line:

```text
epoch time_us eye_x eye_y eye_z torso_x torso_y torso_z qw qx qy qz
```

The line above describes the fields, not literal input. Use one positive epoch, strictly increasing positive microseconds, both marker positions in metres in the same OpenVR world frame, and a normalized HMD-local-to-world quaternion in the stated wxyz order (squared norm within 0.001 of 1). The flag acknowledges independent measurements and a near-stationary pivot model; VRFusion-generated eye position is circular evidence and must not be used. Varied nod/turn and stable torso are needed. Output is a model candidate/aggregate residuals only (exit 0 accepted, 1 refused, 2 invalid); provenance and physical accuracy are not verified. Do not apply automatically.

Строка выше — описание полей, а не строка исходных данных. Нужны одна положительная эпоха, строго возрастающее положительное время в микросекундах, обе метки в метрах в одной системе OpenVR world и нормированный кватернион из HMD local в world в порядке wxyz (квадрат нормы отличается от 1 не более чем на 0,001). Флаг подтверждает независимые измерения и модель почти неподвижного центра вращения. Координаты глаз, вычисленные самим VRFusion, использовать нельзя: это круговое доказательство. Нужны разные наклоны и повороты при устойчивом торсе. Результат — только модельная оценка и агрегированные невязки (0 — кандидат принят, 1 — отказ, 2 — неверный ввод); происхождение и физическая точность данных не подтверждаются. Автоматически не применять.

Do not include private logs, real marker coordinates or device identifiers in reports shared publicly. / Не публикуйте личные логи, исходные координаты реальных меток или идентификаторы устройств.

## Explicit-input floor diagnostics (F2 and R7) / Диагностика пола по явным входным данным

These are separate local advisory tools, not part of live tracking or an automatic calibration. They accept only stdin, never read devices, saved calibration or other files, and do not apply their results. The following commands build the tools locally; the examples use synthetic data, not physical measurements.

Это отдельные локальные диагностические утилиты, не часть живого трекинга и не автоматическая калибровка. Они принимают только stdin, не читают устройства, сохранённую калибровку или другие файлы и не применяют результат. Примеры ниже синтетические.

Windows, x64 Visual Studio Developer Command Prompt (cmd.exe):

```bat
cl /nologo /W4 /WX /EHsc /std:c++17 /utf-8 /O2 tools\diagnostics\floor_gravity_cli.cpp /Fe:floor_gravity_cli.exe
cl /nologo /W4 /WX /EHsc /std:c++17 /utf-8 /O2 tools\diagnostics\walkaround_floor_cli.cpp /Fe:walkaround_floor_cli.exe
floor_gravity_cli.exe --independent-same-frame-vectors < gravity-input.txt
walkaround_floor_cli.exe --independent-floor-points < contacts-input.txt
```

Linux, with g++:

```bash
g++ -std=c++17 -Wall -Wextra -Werror -pedantic -O2 tools/diagnostics/floor_gravity_cli.cpp -o floor_gravity_cli
g++ -std=c++17 -Wall -Wextra -Werror -pedantic -O2 tools/diagnostics/walkaround_floor_cli.cpp -o walkaround_floor_cli
./floor_gravity_cli --independent-same-frame-vectors < gravity-input.txt
./walkaround_floor_cli --independent-floor-points < contacts-input.txt
```

**F2 — floor/gravity discrepancy:** exactly three terminated ASCII lines (LF or CRLF), one space between fields, then EOF. Synthetic aligned demonstration:

```text
VRFUSION_FLOOR_GRAVITY_V1
floor_normal 0 1 0
imu_up 0 1 0
```

For real observations, the two nondegenerate directions must be independently measured and already transformed into the same physical coordinate frame. `imu_up` is the direction opposite gravity-down, not an up direction computed from the floor under test. JSON returns an orientation-sensitive discrepancy angle in degrees (0–180), status (`CONSISTENT`, `WARNING_SKEW`, `CRITICAL_DISCREPANCY`) and `provenance_verified:false`, `mutatesSavedFloor:false`; invalid input has `angle_deg:null`. Fixed inclusive warning/critical thresholds 3°/8° are engineering hypotheses, not certified accuracy limits. Exit 0 consistent, 1 warning/critical, 2 invalid input/usage.

Для реальных наблюдений оба ненулевых направления должны быть измерены независимо и приведены к одной физической системе координат. `imu_up` направлен вверх, противоположно гравитации; нельзя вычислять его из проверяемой плоскости. JSON сообщает угол расхождения 0–180°, статус и два признака отсутствия проверки происхождения/изменения калибровки. При неверном вводе угол равен `null`. Пороги 3°/8° — инженерные гипотезы; коды выхода: 0 — согласовано, 1 — предупреждение/критическое расхождение, 2 — неверный ввод.

**R7 — floor contact fit:** exact header `VRFUSION_FLOOR_FIT_V1`, followed by 4–256 terminated ASCII rows `x_m y_m z_m confidence weight`, with one space between fields, LF/CRLF and EOF. All coordinates must be finite within ±1000 m; confidence is exactly 0 or 1, weight is in (0,1]. Use only independently observed floor contacts in one +Y-up frame, not raw Kinect foot joints, estimated avatar poses, or points projected onto an existing fitted floor. At least three confident samples and sufficient two-dimensional spread are required by the helper. The accepted candidate is `y = slope_x*x + slope_z*z + offset_y_m` with aggregate residuals, spread, sample count and tilt; refusal returns no plane. `provenance_verified`, `calibration_applied`, and `safe_boundary_verified` are always false. Exit 0 accepted model candidate, 1 fit refused, 2 invalid input/usage. No output is a physical floor or chaperone safety proof.

Для R7 нужен точный заголовок `VRFUSION_FLOOR_FIT_V1` и 4–256 завершённых строк `x_m y_m z_m confidence weight`. Координаты конечны, в метрах (±1000); доверие 0 или 1, вес (0,1]. Использовать только независимо измеренные точки контакта с полом в одной системе +Y вверх, а не суставы Kinect, позы аватара или точки, уже спроецированные на оценённую плоскость. Принятый результат содержит коэффициенты кандидата и агрегированные невязки, разброс, число точек и наклон; при отказе плоскость не выдаётся. Флаги проверки происхождения, применения калибровки и подтверждения безопасной зоны всегда false. Коды: 0 — кандидат принят, 1 — отказ аппроксимации, 2 — неверный ввод. Это не доказательство физического пола или безопасной зоны.

For a withheld checkpoint, use the additional `--verify-holdout` option with `--independent-floor-points`. Use exact header `VRFUSION_FLOOR_FIT_V2`, then all `FIT x_m y_m z_m confidence weight` rows before `CHECK` rows, 5–256 total. At least four distinct confident FIT positions and one independent confident CHECK position are required. Every CHECK row must be confident, and XZ positions must be unique across all FIT and CHECK rows, including unconfident FIT. CHECK points must lie strictly inside the confident FIT convex hull in XZ; they never influence the fitted model. The same 25 mm RMS / 60 mm maximum residual limits are engineering checks on independently reserved points. A refusal returns no candidate plane. Synthetic example:

```text
VRFUSION_FLOOR_FIT_V2
FIT -1 0 -1 1 1
FIT 1 0 -1 1 1
FIT 1 0 1 1 1
FIT -1 0 1 1 1
CHECK 0 0 0 1 1
```

Для независимой проверки добавь `--verify-holdout` к `--independent-floor-points`: заголовок `VRFUSION_FLOOR_FIT_V2`, сначала строки `FIT`, затем `CHECK` с теми же пятью полями. Минимум четыре отдельные доверенные точки FIT и одна независимая доверенная точка CHECK, строго внутри выпуклой оболочки FIT в XZ. Каждая строка CHECK должна быть доверенной, а координаты XZ всех строк FIT и CHECK — уникальными, включая недоверенные FIT. CHECK не участвуют в расчёте плоскости; они проверяют её на независимых точках по порогам 25/60 мм. При отказе кандидат не выдаётся. Выпуклая оболочка относится только к математической области измерений, не к безопасной зоне или реальному состоянию пола.

Host-only synthetic checks (no headset, phone, Kinect, GPU or microphone):

```text
python -B tests/test_floor_gravity_cli.py
python -B tests/test_walkaround_floor_cli.py
```

## Offline multi-pose FBT preview (B1) / Офлайн-предпросмотр FBT по трём позам

This standalone tool accepts only explicitly supplied independent reference-marker positions, not live Kinect/VRFusion output. The `--independent-targets` declaration does not authenticate provenance or establish anatomical correctness (including actual T-pose arm extension). Never use a tracker position computed from the profile being evaluated as its own target. No device, live driver, configuration, save or automatic apply is used.

Утилита принимает только явно переданные независимо измеренные положения меток, а не текущие результаты Kinect/VRFusion. Флаг `--independent-targets` обозначает требование независимости, но не подтверждает происхождение и анатомическую правильность данных (включая положение рук в T-позе). Нельзя использовать вычисленные проверяемым профилем координаты трекера как эталон. Нет обращений к устройствам, драйверу, настройкам, сохранения или автоматического применения.

Windows (x64 Developer Command Prompt), or Linux:

```bat
cl /nologo /W4 /WX /EHsc /std:c++17 /utf-8 /O2 tools\diagnostics\multipose_fbt_preview_cli.cpp /Fe:multipose_fbt_preview_cli.exe
multipose_fbt_preview_cli.exe --independent-targets < explicit-input.txt
```

```bash
g++ -std=c++17 -Wall -Wextra -Werror -pedantic -O2 tools/diagnostics/multipose_fbt_preview_cli.cpp -o multipose_fbt_preview_cli
./multipose_fbt_preview_cli --independent-targets < explicit-input.txt
```

Input begins with four terminated ASCII lines (LF/CRLF, exactly one space between fields). The first two lines are literal; the following two illustrate the required comma-separated canonical integers for a zero baseline (not a recommended profile):

```text
VRFUSION_MULTIPOSE_FBT_V1
FRAME unmirrored_unswapped_world_metres
PROFILE 0,0,0,0,0,0,0,0
PRIOR_CM 0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0
```

Then supply 6–32 rows for each of `tpose`, `half_squat`, `step`, in that order. Each row begins `epoch time_ms pose`, followed by 18 numeric fields for each of eight trackers, in order hip, chest, left foot, right foot, left knee, right knee, left elbow, right elbow. The 18 fields are `joint_xyz proximal_xyz axis_right_xyz axis_up_xyz axis_forward_xyz target_xyz` (three scalar fields per vector, not literal field names). Points are metres within ±100 m in one +Y-up world frame; axes are anatomical orthonormal directions with `forward = up × right`. Do not change mirroring, tracker mapping, baseline profile or physical frame within a capture. Use a single positive integer epoch and globally increasing positive millisecond timestamps, at most 600 s total, at least 150 ms per pose, at most 400 ms gaps within each pose and at most 6 cm joint/proximal/target displacement and 10° change of each anatomical axis from its first sample. All rows must be valid; end after the last terminated row, no trailing data. The baseline uses 0–100 percent, and signed integer prior offsets in centimetres (axis ≤20 cm, radius ≤25 cm).

После заголовка нужны 6–32 строки для каждой позы: `tpose`, `half_squat`, `step`, строго в таком порядке. В начале строки `epoch time_ms pose`, далее 18 чисел на каждый трекер: таз, грудь, левая стопа, правая стопа, левое колено, правое колено, левый локоть, правый локоть. На трекер идут тройки координат сустава, проксимальной точки, осей вправо, вверх и вперёд и независимой целевой метки. Точки в метрах (±100 м), одна система world с +Y вверх, ортонормированные анатомические оси (`forward = up × right`). Нельзя менять отражение, порядок трекеров, профиль или систему координат внутри захвата. Одна положительная эпоха, строго возрастающее время в миллисекундах, до 600 с весь захват, минимум 150 мс на позу, интервалы внутри позы до 400 мс, смещение суставов, проксимальных точек и целей от первого кадра не больше 6 см, изменение каждой анатомической оси не больше 10°. Только корректные завершённые строки, без лишних данных. Профиль 0–100 процентов, предыдущие целочисленные смещения в см (до 20 по оси, радиус до 25).

Exit 0 returns one complete model-only JSON proposal (eight signed centimetre triples under `proposed_offsets_cm`, per-tracker RMS and pose spread in metres), with `preview:true`, `provenance_verified:false`, `calibration_applied:false`. Exit 1 refuses the fit with bounded status/masks and **no offsets**; exit 2 invalid input/usage also returns no offsets. Pose discrimination (10 cm squat drop, 12 cm step difference), 6 cm RMS / 5 cm pose-spread and 12 cm maximum per-axis change from the prior offsets are engineering thresholds, not physical accuracy certification. The tool never bypasses the delta guard.

Код 0 — полный модельный JSON-кандидат (8 троек смещений в см, RMS и разброс по позам в метрах); `preview:true`, происхождение не проверено, калибровка не применена. Код 1 — отказ с состоянием и масками **без смещений**; код 2 — неверный ввод/вызов, тоже без смещений. Различимость поз (10 см присед, 12 см шаг), RMS 6 см, разброс 5 см и изменение относительно предыдущих смещений не более 12 см по оси — инженерные пороги, не сертификат точности. Обход ограничения запрещён.

Host-only synthetic test / Синтетический тест без оборудования: `python -B tests/test_multipose_fbt_preview_cli.py`.

## Host-only policy preparation (J6 and F6) / Подготовка диагностик (J6 и F6)

- J6: `AdaptiveArbiter` keeps prior issued `action` as history; only `recommendation` represents eligible advice from current evidence. Unknown/mismatched evidence and backwards timestamps must not produce new advice or bypass the cooldown. The helper is not connected to a live configuration writer; it does not change resolution, rate, codec, color or microphone settings.
- F6: `CodecDoctorRun` is an explicit, bounded host-side collection coordinator for a known independent SDR 8-bit synthetic fixture. It keeps ImageReader pixel/readback evidence separate from SurfaceView unique submitted-output throughput. Scope/owner or lifecycle changes cancel the run; only the real worker teardown may release its reservation. The host fixtures do not launch MediaCodec or prove phone throughput, panel presentation, HDR, recovery, or device compatibility. Results are not cache records and nothing is automatically saved or applied. A real Android adapter and physical verification remain separate work.

- J6: `action` хранит историю выданного решения, только `recommendation` представляет актуальный совет по подтверждённым входным данным. Неизвестные/несовпадающие данные и откат времени не должны создавать новый совет или обходить cooldown. Политика не подключена к изменению настроек стрима, цвета или микрофона.
- F6: `CodecDoctorRun` — ограниченный host-координатор явного запуска для независимо заданного синтетического 8-битного SDR-материала. Проверка пикселей ImageReader и число уникальных отправленных на SurfaceView кадров разделены. Смена владельца/состояния отменяет запуск; освобождение резерва допустимо только после реального завершения worker. Host-тесты не запускают MediaCodec и не подтверждают FPS экрана, HDR, восстановление декодера или совместимость телефона. Результаты не являются записями кеша, ничего автоматически не сохраняется и не применяется. Реальный Android-адаптер и аппаратная проверка — отдельные задачи.

## Selected ADB endpoint revalidation / Повторная проверка выбранного ADB-устройства

A successful ADB state check followed by failed or unavailable battery/USB WLAN metadata is not sufficient to show the phone as connected. The probe rechecks the exact selected endpoint and accepts only a positive `device` response; after an uncertain metadata failure, old battery, charge and USB-derived IP values are discarded even if the device returns. A wireless mDNS alias must still resolve to the original selected service and IP:port before that recheck. Normal available metadata keeps the existing probe path; no additional connect, pairing, phone setting or alternative endpoint is selected during revalidation. Scripted fixtures cover these conditions; no physical phone was used.

Успешная проверка ADB и последующая ошибка или недоступность сведений об аккумуляторе/USB WLAN недостаточны для отображения подключения. Проверяется именно выбранный endpoint, принимается только положительный ответ `device`; после неопределённой ошибки чтения прежние значения заряда, питания и полученный по USB IP отбрасываются даже при восстановлении соединения. Беспроводной mDNS-псевдоним должен до повторной проверки соответствовать исходному сервису и IP:port. При корректных доступных сведениях путь проверки прежний; при повторной проверке нет новых connect/pair, настроек телефона или выбора альтернативного устройства. Сценарии проверяются синтетическими подстановками, без физического телефона.

## HMD presence publication retry (N3) / Повтор публикации присутствия HMD

The existing phone-session activity policy controls local black/standby independently of the SteamVR proximity component. If OpenVR rejects a transient proximity update or the interface is temporarily unavailable, the driver retries the current desired value at the existing 100 ms cadence; a fresh desired revision supersedes a queued retry. Only one native publication is in flight, with activation generation and component-handle fences; stale completion cannot acknowledge a new value or retire a handle from a new activation. Explicit invalid handle/device errors retire the matching component until reactivation. An already entered external call cannot be recalled. No physical headset presence/off-head inference or sensor guarantee is added; synthetic extracted driver tests exercise publication failure/recovery, not live SteamVR.

Существующая политика активности сессии телефона управляет локальным чёрным экраном/ожиданием независимо от proximity-компонента SteamVR. При временной ошибке OpenVR или недоступном интерфейсе драйвер повторяет актуальное значение с прежним интервалом 100 мс; новая текущая ревизия заменяет ожидающий повтор. Одновременно только одна внешняя публикация, проверяются поколение активации и handle компонента. Запоздалое завершение не подтверждает новое значение и не отзывает handle новой активации. Явно неверный handle/device отзывает соответствующий компонент до новой активации. Уже вошедший во внешний вызов запрос невозможно отозвать. Не добавляется доказательство физического ношения шлема или гарантии датчика; тесты извлечённого драйвера синтетические, не живой SteamVR.

## Measured torso anchors for elbow correction (P1) / Измеренные опоры корпуса для коррекции локтя

The optional elbow/torso correction only operates on an inferred elbow when the same frame has measured finite hip, shoulder-center and both shoulder anchors, a measured current-frame floor and a stable room/tilt generation. Skeleton and floor freshness are checked before and after the correction; missing/inferred anchors, cached previous-tilt floor, stale/future samples and untracked elbows do not authorize synthesis. Confident elbow positions, existing profile offsets and mirroring remain unchanged. The extracted driver fixtures test this evidence policy, not physical collision accuracy.

Опциональная коррекция локтя относительно корпуса работает только для inferred-локтя, когда в том же кадре есть уверенно измеренные конечные координаты таза, центра плеч и обоих плеч, измеренная в текущем кадре плоскость пола и стабильная система комнаты/поколение наклона. Свежесть скелета и пола проверяется до и после коррекции; потерянные/предположительные опоры, кеш пола прежнего наклона, просроченные/будущие кадры и NOT_TRACKED локоть не разрешают синтез. Уверенно измеренный локоть, смещения профиля и отражение не меняются. Тесты извлечённого драйвера проверяют правила допуска, не реальную точность коллизий.

## Seated-pose pelvis guard (P2) / Защита таза в предполагаемой сидячей позе

The optional seated heuristic requires regularly refreshed full measured posture cues during its 200 ms entry dwell. Once active, any independently measured contradictory knee, two measured off-floor feet, excessive head drop or an absent/nonupright torso stops synthetic pelvis movement; a missing leg cannot hide a known contradiction in the other. Brief lower-body occlusion is tolerated only for strictly less than 250 ms from the last full plausible observation, with a current plausible head and upright measured torso and independently fresh cached pelvis. Inferior observations never renew that evidence, and measured confident pelvis coordinates remain raw. This does not distinguish a real chair from an identical squat with certainty. Synthetic tests validate the guard, not physical accuracy.

Опциональная эвристика сидячей позы требует регулярно обновляемых полных измеренных признаков в течение 200 мс входа. После активации независимо измеренное противоречие любого колена, обе измеренные стопы вне пола, чрезмерное снижение головы или отсутствующий/наклонённый торс останавливают синтетическое движение таза; пропуск одной ноги не скрывает измеренное противоречие другой. Краткая окклюзия нижней части тела допускается строго меньше 250 мс от последнего полного правдоподобного измерения при актуальной правдоподобной высоте головы, измеренном вертикальном торсе и независимо свежем кеше таза. Слабые измерения не продлевают опору, уверенно измеренный таз сохраняет исходные координаты. Это не доказывает наличие стула и не отличает его абсолютно от геометрически идентичного приседа. Проверки синтетические, физическая точность не подтверждена.

## Coupled-hand tracking guard (P6) / Защита близко расположенных рук

When the optional coupled-hands guard is enabled and one hand is confidently measured, that hand retains its raw measured coordinates and tracking quality. Only the inferior counterpart may be synthesized from a plausible independently measured close pair (nondegenerate separation no more than 16 cm). Such a relation is usable for strictly less than 250 ms from the last both-confident sample; inferior samples do not renew or recursively change it. Far/coincident measured pairs retire the anchor; stale, invalid or room-reset data cannot authorize synthesis. The feature remains off by default. Synthetic driver fixtures verify the guard and per-hand provenance, not real Kinect/controller accuracy.

При включённой опциональной защите близких рук уверенно измеренная рука сохраняет исходные координаты и качество трекинга. Только менее уверенная рука может быть синтезирована на основе независимо измеренной правдоподобной близкой пары (ненулевое расстояние не более 16 см). Такая опора действует строго меньше 250 мс от последнего кадра с двумя уверенно измеренными руками; слабые кадры не продлевают и не изменяют её рекурсивно. Далёкая или совпадающая измеренная пара отзывает опору, устаревшие/некорректные данные или сброс комнаты не разрешают синтез. По умолчанию функция выключена. Синтетические тесты проверяют алгоритм и происхождение каждой руки, но не реальную точность Kinect/контроллеров.

## Native GPU allocation pressure freshness (T3/H4) / Свежесть данных о давлении VRAM

The Control Center accepts current native VRAM advice only from the owned V2 channel: same producer generation and capture epoch, strictly increasing sample sequence and producer `GetTickCount64` timestamp, a complete `END_VRAM` record and age strictly below 2.5 seconds. Duplicate, malformed, old, future or wrong-owner records cannot refresh the observation. Local allocation pressure can be observed in an odd/black capture epoch without implying scene delivery. Old native helpers can still stream, but legacy V1 advice is unavailable. The card is read-only and does not change rendering, codec or network settings. CPU fixtures exercise the native query seam; actual GPU pressure and runtime delivery are not verified by those tests.

Control Center принимает актуальный совет о VRAM только из принадлежащего сессии V2-канала: совпадают поколение производителя и эпоха захвата, порядковый номер и время `GetTickCount64` производителя строго возрастают, запись полностью завершена `END_VRAM`, возраст строго меньше 2,5 секунды. Дубликат, неверная, старая, будущая или чужая запись не обновляет наблюдение. Давление локальной видеопамяти возможно и при нечётной/чёрной эпохе без доказательства доставки сценовых кадров. Старый GPU-помощник может продолжать стрим, но совет V1 недоступен. Карточка ничего не меняет в рендере, кодеке или сети. CPU-тесты проверяют нативный путь; реальное давление GPU и доставка данных ими не подтверждаются.

## Gamepad input re-arm after a route change (G2) / Восстановление ввода геймпада после смены маршрута

After a detected XInput loss, slot/reconnect or requested-route transition, the driver publishes neutral input instead of forwarding held controls. Release all mapped buttons and triggers and center mapped sticks within the existing deadzone. Unmapped physical controls do not block recovery. A later positively connected, mapped-neutral sample and successful neutral publication to both logical controllers are required before normal input resumes; failed component updates retain the barrier and use the existing retry cadence. This does not change ordinary immediately connected startup, haptic routing, the dashboard/menu or configured deadzones. The state machine and extracted production path are tested with synthetic controller calls; actual reconnect behavior and input delivery in SteamVR still need hardware verification.

После обнаруженной потери XInput, переподключения/смены слота или запрошенного маршрута драйвер публикует нейтральное состояние вместо удерживаемого ввода. Отпустите назначенные кнопки и триггеры, верните назначенные стики в текущую мёртвую зону. Неназначенные физические элементы не мешают восстановлению. Нужен следующий подтверждённый подключённый нейтральный кадр и успешная публикация нейтрали обоим логическим контроллерам; при ошибке остаётся барьер и действует прежний интервал повторов. Обычный сразу подключённый старт, вибрация, меню и настройки мёртвой зоны не меняются. Проверены синтетическая машина состояний и извлечённый производственный путь; реальное переподключение в SteamVR требует аппаратной проверки.

## Pinned synthetic AVC readback fixture (F6 preparation) / Синтетический AVC-образец для проверки декодирования

`CodecDoctorAvcFixture` contains 838 bytes of original generated AVC Main, 128×64 YUV 4:2:0 8-bit, limited-range BT.709 SDR. Five independently generated patch frames have exact AUD/SPS/PPS/IDR access units and repeated parameter sets. The manifest assigns unique PTS 100000–500000 µs to these units (not timestamps recovered from a container); each picture has 24 independent Y/U/V center coordinates and expected codes with tolerance of five code values. The pinned bitstream is SHA-256 verified and arrays are returned as copies; APK compilation does not need FFmpeg. `python -B tests/test_codec_doctor_avc_fixture.py` checks the pinned structure and independent patch oracle, and uses local FFmpeg/ffprobe for a CPU decode if available. The actual decode test explicitly skips when either tool is absent. This five-frame source at 10 fps is for image readback correctness only; it cannot establish device throughput, panel presentation, Android compatibility or a cache record. This fixture is used only by the explicit local image-readback adapter below; physical checks remain separate.

`CodecDoctorAvcFixture` содержит 838 байт собственного сгенерированного AVC Main: 128×64, YUV 4:2:0 8 бит, ограниченный диапазон BT.709 SDR. Пять синтетических кадров с независимым эталоном имеют точные блоки AUD/SPS/PPS/IDR и повтор параметров. Манифест назначает уникальные PTS 100000–500000 мкс (это не извлечённые из контейнера метки времени); на кадр есть 24 центральных отсчёта Y/U/V и эталонные значения с допуском пять кодов. Фиксированный поток проверяется по SHA-256, массивы возвращаются копиями; сборка APK не требует FFmpeg. Python-тест проверяет структуру и эталон, а при наличии FFmpeg/ffprobe выполняет программное декодирование. При отсутствии инструмента фактический декод явно пропускается. Пять кадров при 10 fps предназначены только для проверки изображения, не для измерения пропускной способности, частоты панели, совместимости Android или записи кеша. Образец используется только описанным ниже явным локальным адаптером проверки изображения; аппаратные проверки остаются отдельной работой.

### Explicit local AVC readback / Явная локальная проверка AVC

The host-tested `VideoSession.Gate` can reserve a diagnostic worker only after a distinct acknowledged **local** Stop (exact token, monotonic ACK before 5 s; restored settings, remote Stop, a dispatch-failure acknowledgement and late ACK do not grant it) and complete production retirement. A new playback Start revokes the diagnostic and queues the newest production session until the exact diagnostic worker terminates and confirms cleanup. Stale leases cannot release another worker; uncertain cleanup quarantines the gate rather than opening a competing decoder. The explicit app adapter uses this reservation and a process-owned off-main reaper. It never force-releases a stuck native call. Android decoder and real teardown behavior remain unverified on devices.

Проверенный на хосте `VideoSession.Gate` допускает резерв диагностического worker только после отдельного подтверждённого **локального** Stop (точный токен, монотонное время ACK до 5 с; восстановленные настройки, удалённый Stop, ошибка отправки и поздний ACK права не дают) и полного завершения текущего воспроизведения. Новый Start отзывает диагностику и ждёт пока именно её worker завершится и подтвердит освобождение ресурсов; затем может запуститься последняя ожидающая сессия. Устаревший резерв не освобождает чужой worker, при неподтверждённом освобождении gate переходит в карантин вместо открытия конкурирующего декодера. Явный адаптер приложения использует этот резерв и отдельный фоновый reaper процесса; зависший нативный вызов не освобождается принудительно. Реальное поведение Android-декодера и освобождения ресурсов пока не подтверждено.

On Android 10/API 29 or newer, stop tracking locally, wait for the confirmed Stop and free decoder, open the visible focused Settings dialog and tap **Read 5 test frames**. This chooses a single positively identified compatible hardware AVC decoder, reads the known private ImageReader output with exact unique PTS/image timestamps, validates actual output geometry and SDR limited-range BT.709 metadata, and compares 24 Y/U/V center samples per frame. Missing or contradictory metadata, unsupported decoder, mismatched pixels/timestamps or timeout cannot produce PASS. Only all five verified frames with confirmed teardown and the same current visible scope may display success. A pending Start, Cancel or owner/surface/focus/update loss revokes the result; a vendor hang retains exclusive ownership rather than starting a competing decoder. No camera, microphone, network feed, configuration change, measured throughput, display presentation, HDR or cache result. Host Java/source tests and API 34 typecheck are not physical Android verification.

На Android 10/API 29 и новее остановите трекинг локально, дождитесь подтверждённого Stop и свободного декодера, откройте видимое активное окно настроек и нажмите **Проверить 5 кадров**. Выбирается один подтверждённый совместимый аппаратный AVC-декодер, проверяется частный ImageReader по точным уникальным меткам PTS и времени изображений, фактической геометрии и метаданным SDR ограниченного диапазона BT.709, затем сравниваются 24 центральных отсчёта Y/U/V каждого кадра. Недостающие или противоречивые метаданные, неподдерживаемый декодер, несовпадение пикселей/времени или тайм-аут не дают PASS. Успех требует всех пяти проверенных кадров, подтверждённого освобождения ресурса и того же активного видимого окна. Start, отмена, потеря владельца/Surface/фокуса или обновление отзывают результат; при зависании нативного вызова резерв сохраняется вместо открытия конкурирующего декодера. Не используются камера, микрофон, сеть, изменение настроек, измерение FPS, панели/HDR или кеш. Java/source-тесты и компиляция API 34 не подтверждают работу на реальном телефоне.

## Local VRFusion playback mute / Локальное отключение звука VRFusion

Android Settings includes **Mute VRFusion playback locally**. The app-process local latch is independent of the existing PC mute latch; effective playback mute is their OR. PC mute/unmute/toggle changes only the remote latch, so remote unmute cannot undo the local choice. The status shows which mute is requested (not whether playback is connected); existing `AUDIO_MUTED` reports effective mute. Stale Java PCM/proof/fade is fenced across effective mute transitions, including rapid mute/unmute and worker startup. Already-entered native writes and queued platform audio cannot be recalled, so audible silence may take time. Neither latch controls the microphone, Android system volume, routes, permissions, playback/capture leases or audio start; preference is not persisted. Host tests establish policy and ownership, not actual speaker silence or device audio timing.

В настройках Android есть локальный переключатель звука VRFusion. Локальный флаг текущего процесса независим от прежнего флага ПК; эффективное выключение — их логическое ИЛИ. Команды ПК меняют только удалённый флаг, поэтому ПК не отменит локальное отключение. Строка состояния показывает кем запрошено отключение (не состояние подключения), прежнее поле `AUDIO_MUTED` сообщает эффективное отключение. Устаревшие PCM, доказательство записи и fade ограничены сменой эпохи эффективного Mute, в том числе при быстром выключении/включении и старте worker. Уже вошедший в нативную запись звук и системный буфер нельзя отозвать, поэтому звук может затихнуть не мгновенно. Ни один флаг не управляет микрофоном, системной громкостью Android, маршрутами, разрешениями, владением аудио или запуском аудио; предпочтение не сохраняется. Хостовые тесты подтверждают правила и владение, не фактическую тишину динамика или задержку устройства.

## Local decoder observation alongside a power snapshot (J6 preparation) / Локальное наблюдение декодера рядом со снимком питания

In Android Settings, explicitly press **Read local status** during an active, selected video connection. A separate local decoder line may show observed input enqueue timeouts and oversized input counts from one complete post-click interval, only while the same worker, peer lifetime and counter window remain current. The observation expires within eight seconds and clears on focus/route/worker/Surface loss; a stale, missing or ambiguous sample is not interpreted as zero. Actual device behavior with the dialog open remains unverified. A count of zero does not establish stability, throughput, panel presentation or thermal causality. Existing thermal-only advice remains independent; this is not authenticated PC thermal telemetry or a host J6 arbitration. No stream settings, remote telemetry, microphone, codec or persistence are changed by the observation.

В настройках Android явно нажмите **Проверить состояние телефона** во время активного выбранного видеосоединения. Отдельная локальная строка может показать наблюдённые тайм-ауты постановки входных буферов и слишком большие входные данные за полный интервал после нажатия, только пока тот же worker, соединение и окно счётчиков актуальны. Наблюдение истекает за восемь секунд и сбрасывается при потере фокуса, маршрута, worker или Surface; отсутствие или устаревшие данные не считаются нулями. Поведение окна на реальных телефонах пока не проверено. Нулевые счётчики не доказывают стабильность, пропускную способность, частоту экрана или причинную связь с нагревом. Прежняя thermal-рекомендация остаётся отдельной; это не удалённая аутентифицированная телеметрия и не J6 на ПК. Наблюдение не меняет параметры потока, телеметрию, микрофон, кодек или сохранённые настройки.

### Default display mode in the local power snapshot / Режим стандартного дисплея в локальном снимке питания

The same explicit **Read local status** button also takes a read-only Android default-display snapshot while the settings dialog is focused: current physical mode dimensions and fractional refresh rate, advertised maximum for the same dimensions, and independently sampled power saver. Both endpoint mode reads must agree, the display must be valid and interactive in ON/VR state, and the maximum is shown only when the exact observed mode belongs to the validated supported list. Missing, changed or invalid evidence stays Unknown. The historical snapshot is not a continuous monitor; saver plus a lower current mode is a correlation, not evidence that saver caused the change or that the panel actually presents at that rate. Results from other Activity/dialog owners or expired callbacks do not appear. No permissions, OS mode settings, stream behavior, polling or network telemetry change.

Та же явная кнопка **Проверить состояние телефона** делает локальный снимок стандартного дисплея Android в активном окне настроек: размеры текущего физического режима и дробную частоту обновления, заявленный максимум для тех же размеров, отдельно признак энергосбережения. Два чтения режима должны совпасть, дисплей должен быть корректным и интерактивным в состоянии ON/VR, максимум показывается только при наличии точного текущего режима в проверенном списке. Отсутствующие, изменившиеся или неверные сведения остаются «Неизвестно». Это исторический снимок, не постоянный мониторинг; энергосбережение и пониженная частота — корреляция, а не доказанная причина или реальный FPS панели. Просроченный ответ и ответ другого Activity/окна не показываются. Нет новых разрешений, изменения режимов ОС, стрима, опроса или сетевой телеметрии.

## Android local proximity observation (I3) / Локальное наблюдение приближения

In Android Settings, use **Local proximity observation → Read proximity** with the focused settings dialog visible, phone interactive and unlocked, and tracking/video idle. This explicitly registers only a local proximity listener for at most 8 seconds; a valid event less than 2 seconds old is Near if below the sensor's advertised maximum, or Far at that maximum. The sensor may report only changes, so silence and expired or invalid events mean Unknown, not Far. Cancel / clear, focus/owner/route changes, or leaving the eligible state retire the observation. No sensor result is a mounted/removed-headset verdict; nothing is persisted, sent, applied or used to change screen, tracking or audio behavior. An under-display sensor may blink while observing. Host tests and SDK compilation are not a physical sensor test.

В настройках Android выбери **Локальное наблюдение приближения → Читать приближение**, когда окно активно, телефон разблокирован, экран интерактивен, а трекинг и видео не работают. Только по этой команде локальный слушатель приближения регистрируется максимум на 8 секунд. Корректное событие моложе 2 секунд даёт «Близко» при значении ниже заявленного максимума датчика или «Далеко» на максимуме. Датчик может сообщать лишь об изменениях, поэтому тишина, просроченные или неверные события означают «Неизвестно», не «Далеко». Отмена, потеря фокуса, смена владельца/маршрута и выход из допустимого состояния завершают наблюдение. Это не определяет, надет ли шлем; ничего не сохраняется, не передаётся, не применяется и не меняет экран, трекинг или звук. Подэкранный датчик при чтении может мигать. Host-тесты и компиляция SDK не подтверждают работу датчика на реальном телефоне.

## Manual AppKey advice (F3) / Ручная подсказка по AppKey

In **Optics → AppKey advice (manual)**, explicitly enable temporary advice, enter an exact AppKey and up to three permitted optical values, then enter an exact key to preview a matching rule. The key is masked; rules are temporary by default (up to 16). The preview lasts 10 seconds and is cleared by edits, leaving the tab, loss of focus or session revocation. This is hypothetical input, not a verified SteamVR scene. There is no Apply, automatic selection, optical profile write, export or logging of keys. The manual fill button copies only the three current UI numeric draft values into the rule editor, not a key or actual verified live optics; Add remains separate. A successful explicit manual lookup (not Add or the sampled scene) can be compared with the current optical draft, then separately loaded into that draft only. The review freezes the selected-pair permit, binding revision and exact complete draft; it expires with the original 10-second preview and is consumed on confirmation. Only fields present in the rule change, pending optical sends are discarded, and the same 60-second exact-draft Undo applies; no save, Apply, scene-triggered change, or headset command occurs. The separate explicit Save/replace action stores only manually entered rules in the fixed application-private LocalAppData VRFusion/AppKeyRulesV1 file (not encrypted); Load deliberately replaces temporary rules without applying them. The file is not loaded on startup, never includes a sampled native scene key, and is not included in the repository or release payload. Saving an empty set removes saved entries; clearing the card only clears memory. Invalid, foreign, oversized, redirected or occupied files are refused; writes use an owned exclusive lock, checked stage and same-directory replacement.

В **Оптика → Подсказка по AppKey (вручную)** явно включи временную подсказку, введи точный ключ и до трёх допустимых оптических значений, затем введи точный ключ для предварительного просмотра совпавшего правила. Ключ скрыт; до 16 правил по умолчанию временные. Подсказка действует 10 секунд и очищается при изменении ввода, уходе со вкладки, потере фокуса или отзыве сессии. Это ручное предположение, а не подтверждённая сцена SteamVR. Нет применения настроек, автоматического выбора, записи оптического профиля, экспорта и журналирования ключей. Кнопка заполнения переносит лишь три текущих числовых значения интерфейса в поля правила, без ключа и без подтверждения реально применённой оптики; добавление правила отдельно. После успешной ручной проверки (не добавления и не наблюдения сцены) можно сравнить совпавшее правило с текущим черновиком оптики и отдельной кнопкой загрузить в него только указанные поля. Сравнение привязано к точному разрешению выбранной пары, ревизии привязки и всем исходным значениям черновика; действует до конца исходных 10 секунд и погашается после подтверждения. Очередь прежних отправок сбрасывается, доступны 60 секунд точной отмены; без сохранения, применения, автосмены сцены или команд шлему. Отдельная кнопка сохранения заменяет локальный файл с введёнными вручную правилами в LocalAppData VRFusion/AppKeyRulesV1 (без шифрования), кнопка загрузки заменяет временный набор без применения. Автозагрузки нет; ключ подсмотренной сцены не записывается, файл не попадает в репозиторий или сборку. Сохранение пустого набора удаляет сохранённые записи; очистка карточки очищает только память. Неизвестный, испорченный, слишком большой, перенаправленный или занятый файл отклоняется.

An additional explicit **Compare SteamVR scene snapshot** action is available
only with a verified current binding and the owned active launcher.
It uses the existing single OpenVR background worker, never starts SteamVR,
and does not enumerate installed applications or poses for this request.
The worker checks the scene PID before, between and after two bounded
exact-key reads, and compares against a temporary copy of the user's rules.
Missing, changing or malformed evidence remains unknown. Only a numerical
draft or a fixed outcome category returns, never a PID or the observed key.
The result expires from request start at 1.8 seconds and is discarded on
rule edits, scope replacement, launcher end, focus loss or tab exit.
Cancellation discards the queued rule copy without waiting for a blocked
native accessor; the worker takes that copy only after the scene read.
This is a sampled observation, not continuous scene identity or permission
to apply settings; an unobserved scene change cannot be excluded. There is
no polling, automatic profile selection, Apply, persistence or export.
Mock accessors and headless GUI tests cover this path; the actual OpenVR
call is not hardware-verified.

## Offline calibration and handoff preparation / Оффлайн-подготовка калибровки и передачи сессии

The local AVC readback result requires the exact diagnostic worker to terminate and confirm cleanup before it can appear in the still-current settings dialog. A competing decoder reservation, production start, loss of the local Stop receipt, expiry, or scope change invalidates the result. It does not populate the production codec cache or report throughput. The F1 primary handoff state machine uses the existing IMU lease authority and explicit neutral/reset and decoder-ready evidence; it does not switch phones in the running product. The P4 heading calculation requires independently provided Kinect origin, world-to-floor transform and fresh measured HMD pose. The F7 mask presenter accepts only a current authorized in-process 40×30 receipt for a dedicated preview; there is no live mask source or transport yet. Neither P4 nor F7 constitutes a tracked physical boundary, calibration accuracy or safety measurement.

Локальный результат AVC readback появляется в актуальном окне настроек только после завершения точного диагностического потока и подтверждения очистки. Конкурирующее резервирование декодера, запуск видео, отзыв локального Stop, истечение срока или смена области отменяют результат. Рабочий кэш кодеков не заполняется, пропускная способность не измеряется. Машина состояний F1 использует существующее разрешение IMU и явное подтверждение нейтрали/сброса и готовности декодера; переключения телефонов в работающем приложении пока нет. Расчёту направления P4 нужны независимо предоставленные положение Kinect, преобразование мира в систему пола и свежая измеренная поза HMD. Адаптер F7 принимает только актуальную разрешённую внутрипроцессную маску 40×30 для отдельного предварительного просмотра; живого источника и транспорта масок пока нет. P4 и F7 не подтверждают физическую границу, точность калибровки или безопасность.

## Offline input and media recovery checks / Оффлайн-проверки ввода и восстановления медиа

The C5 input-owner adapter reuses the existing G2 neutral publication barrier. The system-menu opt-in remains disabled in the live driver; no new menu controls or haptic actions are activated. The synthetic replay command `python tools/diagnostics/run_pose_replay.py --joint-confidence` adds a shadow-only B2 diagnostic to the fixed replay. It distinguishes synthetic measured, held, lost and reacquiring states, with an independent synthetic reference; it does not change the replayed pose or establish real tracking accuracy.

Адаптер владения вводом C5 использует существующий барьер публикации нейтрали G2. Режим системного меню в работающем драйвере по-прежнему выключен; новые команды меню и вибрация не активируются. Команда `python tools/diagnostics/run_pose_replay.py --joint-confidence` добавляет к фиксированному синтетическому повтору теневую диагностику B2: состояния измерения, удержания, потери и восстановления с независимым синтетическим эталоном. Позы не изменяются, точность реального трекинга не подтверждается.

The native HEVC single-layer Annex-B validator rejects a mixed coded-slice NAL type within an access unit while preserving valid same-type multi-slice pictures. The raw FFmpeg quarter-second GOP uses the same midpoint rounding as the native encoder. This is format validation and policy consistency, not a measured latency/bitrate improvement. For Android playback K7, a new AudioTrack cannot be allocated while an earlier worker still owns its playback resource. Only confirmed release by that exact worker frees the slot; uncertain release quarantines it. Waiting for an otherwise valid explicit playback owner is bounded, and the deadline is checked again after reservation before native allocation. No microphone consent, route, codec or settings policy is changed; actual audible recovery needs a device test.

Нативный валидатор однослойного HEVC Annex-B отклоняет смешанные типы VCL NAL внутри одного access unit, сохраняя корректные многосрезовые кадры одного типа. GOP сырого пути FFmpeg на четверть секунды использует то же округление половины, что и нативный энкодер. Это проверка формата и согласование политики, а не замер выигрыша задержки или битрейта. В Android K7 новый AudioTrack не создаётся, пока предыдущий рабочий поток владеет ресурсом воспроизведения. Только подтверждённое освобождение тем же потоком снимает резервирование; неопределённое освобождение переводит его в карантин. Ожидание при действующем явном разрешении ограничено, срок дополнительно проверяется после резервирования до нативного выделения. Нет изменения разрешения микрофона, маршрута, кодека или настроек; фактическое восстановление звука ещё требует проверки на устройстве.

## Local Android information-box orbit / Локальное смещение информационных блоков Android

The existing orbit preference (enabled by default for legacy settings) moves only the same two static information boxes, by at most ±2 physical pixels on each axis. A monotonic 25-second step controls the movement; a gap greater than 50 seconds resets to neutral without catching up missed steps. Loss of focus, pause, Surface or video-worker transitions reset the offset. The operation is local UI only; it does not move the video, eye viewports or other controls. The 32 source-contract tests passed and the SDK 34 APK compiled without installation. This is not a measured OLED wear reduction, burn-in prevention guarantee, or physical-panel test.

Прежняя настройка смещения (по умолчанию включена в старых настройках) перемещает только те же два статичных информационных блока, максимум на ±2 физических пикселя по каждой оси. Шаг задаётся монотонным интервалом 25 секунд; промежуток больше 50 секунд возвращает блоки в нейтральное положение без накопленного перемещения. Потеря фокуса, пауза, смена Surface или видеопотока сбрасывают смещение. Изменяется только локальный интерфейс: видео, вьюпорты глаз и остальные элементы не перемещаются. Все 32 проверки исходного контракта прошли, APK с SDK 34 собран без установки. Это не замер износа OLED, не гарантия предотвращения выгорания и не проверка физической панели.

## Offline comfort-vignette presenter / Оффлайн-адаптер виньетки комфорта

The overlay adapter is an offline, unwired presentation seam: it requires explicit enablement, an exact process-local owner/epoch/lease receipt, and verified ordering for a dedicated handle. It bounds opacity to 0.65, rejects stale or ambiguous evidence, and rechecks receipt freshness and backend generation before returning a visible result even when a cached texture is reused. On expiry it retires the presenter and attempts alpha-zero, hide and clear; a failed suppression is reported, not called hidden. Reported opacity is the last value actually sent to the backend. The eight focused release tests used synthetic backends only. No production sort-order backend or authenticated runtime input is connected: live activation, actual SteamVR compositor ordering, GPU cost, field-of-view coverage and comfort are unverified. It is not a live comfort or performance feature.

Адаптер оверлея — офлайн-компонент без подключения к рабочему рендерингу: нужны явное включение, точное внутрипроцессное подтверждение владельца/эпохи/аренды и проверенный порядок слоёв отдельного дескриптора. Непрозрачность ограничена 0,65; устаревшие или неоднозначные данные отклоняются. Перед результатом видимости повторно проверяются актуальность подтверждения и поколение backend, даже при повторном использовании текстуры. При истечении срока адаптер завершает работу и пытается установить нулевую непрозрачность, скрыть и очистить слой; ошибка подавления отмечается явно, а не считается скрытием. Отображается последнее фактически отправленное backend значение. Восемь целевых release-тестов выполнены только с синтетическим backend. Рабочий backend порядка слоёв и аутентифицированный источник данных ещё не подключены: живое включение, порядок слоёв SteamVR, стоимость на GPU, покрытие поля зрения и комфорт не проверены. Это не работающая функция комфорта или ускорения.

## Offline SDR luma-contrast reference / Оффлайн-эталон контраста SDR

This opt-in-by-design reference remains unwired: it accepts bounded 8-bit SDR H.264/HEVC inputs, validates the exact 64-bit generation and frame geometry, and processes each eye independently into a separate copy. Rejected, stale or standby input bypasses the effect. Host CPU tests and strict MSVC/HLSL compilation passed; no shader execution on a GPU was verified. One synthetic FFmpeg A/B fixture (256×128, 15 frames, 400 kbit/s) measured a decoded edge statistic of 0.071671 versus 0.073741 and output sizes of 5383 versus 5903 bytes; source chroma drift in the reference was zero. These numbers describe only that synthetic fixture, not improved perceptual quality, real-game bitrate, latency, throughput or headset presentation. No live encoder path, option or format changed.

Этот эталон с явным включением пока не подключён к рабочему потоку: принимает ограниченный 8-битный SDR H.264/HEVC, проверяет точное 64-битное поколение и геометрию кадра, обрабатывает каждый глаз независимо в отдельной копии. Отклонённые, устаревшие кадры и режим ожидания обходят эффект. CPU-тесты и строгая компиляция MSVC/HLSL прошли, выполнение шейдера на GPU не проверялось. В одном синтетическом A/B-тесте FFmpeg (256×128, 15 кадров, 400 кбит/с) статистика границы декодированного изображения составила 0,071671 против 0,073741, размеры файлов — 5383 против 5903 байт; дрейф цветности исходного эталона равен нулю. Это результат только данного образца, не доказательство улучшения воспринимаемого качества, битрейта игры, задержки, пропускной способности или изображения в шлеме. Рабочий энкодер, настройки и формат потока не изменены.

## Local adaptive resource advice / Локальная адаптивная подсказка по ресурсам

The explicitly enabled, read-only Control Center advice uses only current native VRAM V2 evidence. It validates the exact producer epoch, sequence and observation time; missing, partial, unsupported or ambiguous evidence remains Unknown and yields no recommendation. Route changes, including changes before the first opt-in, require a strictly newer receipt and explicit re-enablement; an A→B→A transition does not restore the old advice. The cooldown remains scoped to the same current route. The 33 focused release tests passed (9 advice, 15 stage telemetry, 9 diagnostic snapshot), including two first-opt-in route regressions. This is host-side advice, not a measured thermal or VRAM intervention: no encoder, driver, transport, settings, or device action is issued.

Явно включаемая подсказка Control Center только для чтения использует актуальное подтверждение native VRAM V2. Проверяются точные эпоха источника, последовательность и время наблюдения; отсутствие, неполнота, неподдерживаемые или неоднозначные данные остаются «Неизвестно», без рекомендации. Смена маршрута, в том числе до первого включения, требует строго более нового подтверждения и повторного явного включения; переход A→B→A не восстанавливает прежнюю подсказку. Интервал между подсказками сохраняется только в том же актуальном контексте. Все 33 целевых release-теста прошли (9 подсказок, 15 телеметрии этапов, 9 диагностических снимков), включая две регрессии маршрута до первого включения. Это локальная рекомендация, не измеренное воздействие на температуру или VRAM: команды энкодеру, драйверу, транспорту, настройкам или устройству не отправляются.

## Offline phone-mount alignment preview / Оффлайн-предпросмотр установки телефона

The typed reference separates a local phone-to-head mount-pitch hypothesis (±10°) from relative left/right vertical disparity (±15 declared source pixels, split symmetrically with zero net shift). It requires the exact current phone/mount pair, generation and valid provenance; unknown, stale, cross-pair or revoked evidence is rejected. The offline CLI accepts strict synthetic or explicitly operator-declared input and reports `provenance_verified=0` and `runtime_applied=0`. Independent host MSVC and CLI cases passed. No world horizon, Kinect floor, IPD, yaw, runtime transform or setting is inferred or changed; these are not physical alignment or comfort measurements.

Типизированный эталон разделяет локальную гипотезу наклона телефона относительно головы (±10°) и относительное вертикальное расхождение глаз (±15 заявленных пикселей исходного кадра, симметрично с нулевым суммарным сдвигом). Требуются точная актуальная пара телефон/крепление, поколение и допустимое происхождение данных; неизвестные, просроченные, чужие или отозванные сведения отклоняются. Офлайн-CLI строго принимает синтетические либо явно заявленные оператором данные, возвращая `provenance_verified=0` и `runtime_applied=0`. Независимые проверки MSVC и CLI прошли. Горизонт мира, пол Kinect, IPD, ориентация, рабочие преобразования и настройки не выводятся из этих данных и не меняются; это не замер физической юстировки или комфорта.

For a manual, explicitly operator-declared observation, `phone_mount_alignment_cli --independent-mount-observation` reads exactly four terminated lines from stdin, with the actual source frame dimensions rather than implicit defaults. Use two rows of the **same feature**, already measured in the declared source pixel coordinates; `left − right` is the signed disparity, corrected symmetrically by `−d/2` and `+d/2`. The separate local mount pitch is supplied by the operator, not inferred from a horizon. Synthetic example (not a measured phone):

```text
VRFUSION_PHONE_MOUNT_OBSERVATION_V1
SOURCE 2160 1080 0
POSE 0 0 0
MEASURE 0 543 537
```

Режим `--independent-mount-observation` принимает ровно четыре завершённые строки с явно указанным размером исходного кадра, локальной позой и наблюдением. Строки слева/справа должны относиться к одной и той же реально замеченной метке в заявленных пикселях. Разница `left − right` делится на симметричные поправки с нулевым суммарным сдвигом. Локальный наклон крепления задаёт оператор; горизонт не вычисляется. Пример синтетический; результат не подтверждает происхождение измерений, не сохраняет настройки, не применяет калибровку и не доказывает физический комфорт.

## Offline software callback phase advice / Оффлайн-подсказка по фазе программных callback

The phase estimator is strictly off by default and models software callback timing relative to the virtual PC VSync grid, not scanout, photons, latency or panel refresh. It bounds the externally supplied clock-offset uncertainty and drift, validates exact session/generation/clock domains, rejects ambiguous wrap, reordered or expired samples, and requires a fresh scope when the route or clock changes. The host checks covered 819 + 1000 synthetic cases; a period moving between opposite allowed extremes gave 98 µs and 196 µs model-phase differences across one and two intervals, respectively, covered by the reported uncertainty. These are synthetic bounds, not hardware measurements. The driver's actual timing grid is unchanged; nothing is applied or sent.

Оценка фазы строго выключена по умолчанию и моделирует время программного callback относительно виртуальной сетки VSync ПК, а не физическую развёртку, момент свечения, задержку или герцовку панели. Ограничиваются внешне заданные неопределённость смещения часов и дрейф, проверяются точные сессия, поколение и домены часов; неоднозначный переход фазы, переставленные или просроченные отсчёты отклоняются. При смене маршрута или часов необходим новый контекст. Хостовые проверки охватили 819 + 1000 синтетических случаев; изменение периода между противоположными допустимыми границами дало различия фазы модели 98 мкс и 196 мкс за один и два интервала соответственно, покрытые заявленной неопределённостью. Это синтетические границы, не аппаратный замер. Рабочая сетка тайминга драйвера не изменена, ничего не применяется и не передаётся.

## Offline per-eye focus-zoom geometry / Оффлайн-геометрия увеличения для каждого глаза

The synthetic preview independently computes an isotropic crop for each eye around its own fixed optical center; it never crops around the combined SBS center. Only explicit local SDR opt-in and a current valid hold receipt permit an active decision. Release, invalid or stale input, scope/route change or failed rearm return to exact 1× bypass, with bounded receipt age. Host verification passed 432 synthetic geometry cases and 18 safety cases. No pixels are sampled or changed, no live button binding, projection or rendering exists, and no readability, optical-calibration or comfort improvement is established.

Синтетический предпросмотр независимо рассчитывает изотропное кадрирование каждого глаза вокруг его собственного фиксированного оптического центра, а не вокруг центра общего SBS-кадра. Активное решение возможно только при явном локальном включении SDR-режима и актуальном действительном подтверждении удержания. Отпускание, неверные или просроченные данные, смена контекста/маршрута либо неподтверждённое повторное включение возвращают точный обход 1×; возраст подтверждения ограничен. Хостовые проверки прошли 432 синтетических геометрических случая и 18 сценариев безопасности. Пиксели не считываются и не меняются, рабочая привязка кнопки, проекция или рендеринг отсутствуют; читаемость, точность оптической калибровки и комфорт не подтверждены.

## Offline SDR picture-in-picture preview on Main10 / Оффлайн-предпросмотр SDR «картинка в картинке» поверх Main10

The offline reference accepts only validated bounded rectangles with widths divisible by four. Dolby Vision is unconditionally rejected; HDR10+ dynamic metadata is unverified, so the preview concerns only the base PQ signal, not actual HDR10+ composition. Paper-white scaling and a shared luminance baseline are hypotheses. CPU and HLSL use half-away-from-zero rounding; formula-family agreement does not establish byte parity with production GPU output. Strict host MSVC checks with and without NDEBUG and HLSL compilation passed, without shader dispatch. No live consumer, physical color or photometric measurement was verified.

Оффлайн-эталон принимает только проверенные прямоугольники в допустимых границах с шириной, кратной четырём. Dolby Vision безусловно отклоняется; динамические метаданные HDR10+ не проверены, поэтому предпросмотр относится только к базовому сигналу PQ, а не к реальной композиции HDR10+. Масштабирование уровня белого (paper white) и общая опорная яркость являются гипотезами. CPU и HLSL округляют половинные значения от нуля; совпадение семейства формул не доказывает побайтовое совпадение с рабочим GPU. Строгие хостовые проверки MSVC с NDEBUG и без него и компиляция HLSL прошли, шейдер не запускался. Рабочий потребитель, физическая цветопередача и фотометрические измерения не подтверждены.

## Offline local flat-window orientation reference / Оффлайн-эталон ориентации локального плоского окна

This reference adjusts only local flat-window orientation: it requires the exact current scope and short receipt TTL, bounds the correction to 0.35°, smoothly passes deliberate motion through, and treats equivalent quaternions q and −q identically. Host verification covered 12,000 synthetic updates. In one reference scenario only, 0.2° oscillation at 4 Hz had about 67% lower RMS; 15°/s deliberate motion passed through without rebound. These are synthetic model results, not evidence for real HMD/world/FBT transforms, pixel presentation, latency or comfort.

Эталон корректирует только локальную ориентацию плоского окна: требует точный актуальный контекст и короткий срок действия подтверждения, ограничивает коррекцию 0,35°, плавно пропускает намеренное движение и одинаково обрабатывает эквивалентные кватернионы q и −q. Хостовая проверка охватила 12 000 синтетических обновлений. Только в одном эталонном сценарии колебания 0,2° на частоте 4 Гц дали снижение RMS примерно на 67%; намеренное движение 15°/с прошло без обратного выброса. Это синтетические результаты модели, не доказательство корректности реальных преобразований HMD/мира/FBT, изображения, задержки или комфорта.

## Offline hand-gesture draft / Оффлайн-модель жестов руки

This synthetic reference accepts a bounded 320×240 sensor grid and a hand ROI of at most 64×64, with supplied positive unique segmentation and exact selected body, hand, session, epoch, generation and provenance. Invalid, occluded, ambiguous or stale evidence is Unknown and neutral. Rearming is explicit and requires four consecutive open-hand samples over at least 120 ms; three consecutive fist samples over at least 90 ms may then produce a hypothetical grip draft. Trigger/pinch are unavailable. Loss, menu or disconnect neutralizes the draft immediately on poll/update. Strict host MSVC checks passed 117 synthetic shapes, 18 invalid ROI cases and 10 loss/ABA/rollback tests. No real Kinect segmentation, accuracy, SDK, camera, IR, microphone or live input was tested or demonstrated.

Синтетический эталон принимает ограниченную сетку датчика 320×240 и область руки не более 64×64 при явно предоставленной положительной однозначной сегментации и точном соответствии выбранного тела, руки, сессии, эпохи, поколения и происхождения данных. Неверные, закрытые препятствием, неоднозначные или просроченные данные означают «Неизвестно» и нейтральное состояние. Повторное включение явное: нужны четыре последовательных отсчёта открытой ладони за период не менее 120 мс; затем три последовательных отсчёта кулака за период не менее 90 мс могут дать лишь гипотетический результат захвата. Нажатие курка и щипок недоступны. Потеря данных, меню или отключение немедленно возвращают нейтральное состояние при опросе/обновлении. Строгие хостовые проверки MSVC прошли: 117 синтетических форм, 18 неверных областей интереса и 10 сценариев потери/ABA/отката. Реальная сегментация Kinect, точность, SDK, камера, ИК, микрофон и рабочий ввод не проверены и не продемонстрированы.

### Offline optical fit and rotational ray-space preview (A5/D5, A1/D1)

- **Lens reference model:** the per-eye, per-channel radial fit uses explicitly synthetic or operator-declared normalized radii with exact declared scope, bounded residual and analytic derivative monotonicity checks. Bounded XY mapping uses each supplied center/radius, rejects invalid calibration even at the center, and does not clamp an out-of-domain inverse. The IPD preview uses either tangent shift or pixel shift, never both. ProjectionRaw baseline is left/top −1 and right/bottom +1. Strict host tests and six synthetic CLI fits pass; no measured lens parameters, real optical calibration or runtime application.
- **Rotational reference model:** inverse sampling maps the current per-eye ray into the rendered view using `inverse(qRendered) * qCurrent` in the same explicitly selected basis. Fresh exact frame/pose/session/epoch/projection receipts, unflipped SDR ray space, bounded rotation and a per-eye source inset are required. OFF/equivalent orientation is identity; invalid, outside, behind and guard-band results must not sample. 2,689 analytic ray cases and invalid/stale cases pass; this is not a GPU shader, actual timewarp, overscan, head-pose change, distortion or physical latency evidence.
- **Оптическая модель:** аппроксимация радиальных коэффициентов отдельно для каждого глаза и канала, только по синтетическим или явно заданным данным. Проверяется монотонность на всей области, ограничен невязочный порог; обратная функция отвергает недопустимые точки и коэффициенты даже в центре. Сдвиг проекции и пиксельный IPD взаимоисключающи. Локальные тесты и шесть синтетических примеров CLI прошли; реальной калибровки и применения к драйверу нет.
- **Вращательная модель:** обратное преобразование луча из текущего вида в отрисованный через `inverse(qRendered) * qCurrent`, с проверкой основания координат, кадра/позы, эпохи, свежести, SDR и безопасной границы каждого глаза. OFF — точное тождество; вне поля, позади плоскости или в защитном отступе источник не выбирается. 2 689 аналитических сценариев прошли; это математический предпросмотр, не доказательство реального timewarp, изменения задержки или качества изображения.

### Virtual release and grip profile reference (R2)

- Release-velocity history accepts measured, finite samples only; an invalid/inferred or implausible sample clears the buffer, preserving the timestamp high-water mark. Backward time retires the current epoch; recovery requires a new epoch or explicit reset. An estimate cannot use a future sample, a stale newest sample or a disabled history. The reference does not generate release events or change controller velocity.
- Optional local grip geometry proposes a bounded, typed per-hand position/orientation draft (≤0.15 m, ≤30° hypothesis) only for the exact current declared profile and a fresh measured pose. Disabled/identity returns no draft; unknown/mismatched/stale data cannot affect the original pose. Strict C++17 synthetic tests cover loss/replay, epoch transitions, local rotation/translation and exact OFF. No actual controller integration, application velocity behavior or ergonomic validation.
- История скорости очищается при INFERRED, недопустимом измерении и скачке скорости; откат времени отключает текущую эпоху. Предпросмотр локального смещения хвата ограничен 0,15 м и 30° (гипотеза), только для совпадающего профиля и свежей позы. OFF сохраняет исходную позу; реального управления, события отпускания или ускорения игрового объекта нет.

### Passive beam-angle evidence reference (C3)

- Explicit opt-in local advisor for caller-supplied horizontal Kinect-array azimuth and confidence, scoped to the exact selected session/sensor/owner/epoch/generation and declared provenance. Three consecutive high-confidence fresh observations are needed to enter; lower confidence may only sustain an existing advisory. Invalid, stale, contradictory, skipped or disconnected observations remove the advisory; clock rollback or scope mismatch retires it. No microphone access, PCM, active chirp, speaker identification, 3D location, HMD/FBT orientation or live SDK proof. Strict synthetic C++17 tests exercise angle/confidence bounds, expiry, conflict, replay, rollback, disconnect and opt-out.
- Опциональная локальная модель горизонтального азимута и достоверности по переданной оценке массива Kinect. Три свежих согласованных наблюдения для появления рекомендации; при потере данных результат отсутствует. Смена области идентичности или откат часов прекращают текущую сессию. Микрофон не активируется, PCM не записывается, личность говорящего и физическая точность угла не определяются.

### Kinect capture-route readiness preview (C4)

- Caller-supplied Kinect capture-endpoint and phone-mic-stopped receipts must be fresh and match the explicitly selected session, owner, route epoch, sensor and endpoint generation. No default endpoint is changed and no capture lease is granted. If a separate fresh measured head receipt and declared beam capability are present, compute a bounded horizontal array-local angle `atan2(x,z)`; otherwise return readiness without a beam hint. Disconnection, opt-out or unknown capture/phone state fail closed. Strict synthetic tests check the scope, stale and invalid head evidence, front-range limits and reference angle. The result is not proof of AEC, beam control, microphone quality or actual WASAPI/SDK capture.
- Предпросмотр готовности маршрута микрофона Kinect требует явного выбора, свежих подтверждений доступности источника и остановки микрофона телефона в той же области сессии. Направление `atan2(x,z)` вычисляется только по свежей измеренной позиции головы и заявленной поддержке beam; иначе подсказки нет. Захват, смена устройства по умолчанию, эхоподавление и управление реальным микрофоном не выполняются.

### Panel scanout timing reference (R5)

- This offline model maps normalized logical image coordinates back to the native panel orientation (0/90/180/270) and evaluates the relative time fraction along a caller-supplied direction and active duration. It requires the exact panel/mode/session/projection receipt, expiry, declared external measurement or explicit synthetic-preview opt-in, a valid rendered-ray receipt and SDR with no prior full-frame warp. Unknown direction, stale calibration or wrong mode stays OFF/Unknown; Android rotation and software VSync never infer physical scanout. 1,296 analytic coordinate cases plus invalid/expiry tests pass. The example 4/8 ms differences are synthetic hypotheses, not a measured OLED timing, shader integration or photon latency claim.
- Модель R5 преобразует логическую координату в физическую систему панели при поворотах 0/90/180/270 и рассчитывает относительное время только по явно заданной калибровке направления/длительности. Без совпадающего свежего режима и доказательства исходной позы компенсация не применяется. 1 296 аналитических сценариев; реальная развёртка, задержка фотонов и комфорт не измерены.

### Planar marker pose preview (H1)

- Offline camera-local square-marker pose from declared rectified 640x480 intrinsics, ordered corners and exact marker/session/calibration scope. Requires opt-in, fresh evidence, bounded marker size and reprojection error; rejects degenerate geometry, mirrored order and excessive tilt. 120 independently projected synthetic poses plus invalid-input checks pass strict MSVC. No physical marker detection, floor alignment, camera access, or runtime pose correction claimed.
- H1: оффлайн-оценка положения квадратного маркера по четырём углам и заданной калибровке камеры. Проверено 120 синтетических положений; захват камеры, реальное распознавание и коррекция FBT не выполняются.

### Hybrid position preview (A3/D3)

- Position-only reference for caller-supplied calibrated, time-aligned VIO room-space metre deltas and measured Kinect head anchors. Explicit opt-in; fresh positive tracking, camera visibility, lighting and thermal receipts; exact phone, sensor, body, session, epoch and calibration. Seed from a zero delta and a valid anchor, bound relative velocity/travel and correction per update, retire on stale/missing evidence, large discrepancy, replay, scope change or clock rollback. 1,000 analytic translation cases and synthetic negative cases pass strict MSVC. No ARCore/optical-flow acquisition, physical extrinsic or latency calibration, orientation, full 6DoF, camera access or runtime correction.
- A3/D3: эталонная модель только позиции по явно согласованным относительным смещениям VIO и измеренным якорям Kinect. 1 000 аналитических перемещений; при потере данных модель прекращает выдачу результата. Реальная камера, ARCore, калибровка и полноценный 6DoF пока не проверены.

### Local charging temperature observation (R6)

- Two explicit fresh Settings power snapshots with the same known external plug type and CHARGING status, sampled 15–120 seconds apart in the same open dialog, can show the signed battery temperature difference and interval. Missing/expired/duplicate/rollback or changed charging evidence clears the comparison. The reading does not establish that charging continued between snapshots, cause of heating, charger wattage, battery health, or OEM bypass support. No polling, system writes, power-mode changes or data export. Host PowerDiagnosticsTest and signed SDK34 APK build passed.
- R6: два ручных локальных замера при совпадающем типе питания и статусе зарядки показывают разницу температуры. Это не контрольный A/B-тест, не мощность зарядника и не доказательство причины нагрева. Нет изменения настроек питания или передачи результатов.

### Playback fill-level drift reference (B7/K7)

- Offline PI advisor for a fixed 48 kHz playback-only queue: exact selected stream, route, endpoint and format generations, fresh ordered frame ledger and continuous current owner required. Bounded correction ±1000 ppm and slew 1000 ppm/s, conditional integration and retirement on transport loss, large queue excursions, format change or discontinuity. Positive correction means consume more nominal source frames per rendered frame. In five 600-second synthetic queue simulations at −500/−100/0/+100/+500 ppm, worst fill deviation was 67.69 frames and final error below 0.5 frame; this is a model, not measured hardware drift or actual resampler/PCM quality. No audio devices, microphone or playback capture were opened and no live ratio is applied.
- B7/K7: эталонный PI-регулятор заполнения буфера воспроизведения 48 кГц; ±1000 ppm и ограничение темпа изменения. Пять синтетических сценариев по 600 секунд, максимальное отклонение 67,69 кадра. Не замер дрейфа устройств, не реальный ресэмплинг и не включение микрофона.

- Fractional playback reference: 32-tap Blackman-windowed sinc, Q32 source phase, 15-frame retained history and 16-frame required lookahead. Five generated 1 kHz stereo/DC cases at ±1000/±500/0 ppm, byte-exact chunk parity, saturated DC rails and invalid owner/continuity/ratio fixtures passed strict MSVC. Worst sine reference error 1.142 signed-16-bit counts for this test alone; no high-frequency quality, real-time performance, measured drift, device audio or production integration claim. The reference does not render real microphone data or change current routing.
- Оффлайн-ресэмплер: 32 отвода sinc с окном Blackman, дробная фаза Q32; одинаковый результат при разбиении потока на куски. Проверены синтетическая синусоида 1 кГц, постоянный уровень, пределы и потеря владельца. Реальная производительность/качество и аудиомаршрут не проверены.

### Isolated NVENC dynamic bitrate evidence (R8)

- Test-only native consumer build, excluded from default executable, with explicit localhost SDR/CBR 60 fps, 5-second gate, capability query, identical geometry/codec/epoch and no outstanding surface/bitstream. After 60 sent frames, `nvEncReconfigureEncoder` succeeded for H.264 12→24 Mbps and HEVC 24→12 Mbps; independently verified parameter sets plus IDR at AU 60, 300 decoded frames per run, same format/color. Actual two-run fixture passed twice; default build rejects the diagnostic flag. Not a measurement of target bits/s, live Android/SteamVR continuity, HDR/DV or rollback/user control. No microphone or persistent settings changed.
- R8: на реальном NVENC успешно изменена заданная скорость CBR в изолированной тестовой сессии H.264 и HEVC, при неизменных параметрах. В обоих случаях 300 декодированных кадров и IDR на границе №60. Рабочий consumer и маршруты не изменены; живой режим, телефон и откат не доказаны.

### Explicit local Windows network evidence (L3)

- The two opt-in ignored tests named `local_system_*_snapshot_readonly` exercise the production IP Helper and Firewall COM readers without binding a socket, starting a service, enumerating rules/addresses or changing policy. Run on a Windows machine with `cargo test --release --offline --locked --manifest-path vrfusion_ui/Cargo.toml local_system_ -- --ignored --nocapture`. Only aggregate table-availability/presence counts and active-profile/known-field counts are printed. A failed or incomplete observation is not a port-conflict, bind, effective-policy or reachability verdict. They are excluded from normal CI.
- L3: два ручных теста существующей диагностики портов и профилей Firewall Windows; только чтение и агрегированные счётчики. Они не меняют брандмауэр и не доказывают доступность по сети; обычный CI их не запускает.
- H6 has a separate ignored `local_system_usb_snapshot_readonly` fixture using the production PnP metadata census and cancelled-request path. It prints only camera-function devnode counts, problem count, relation category and ADB-compatible node count, never raw IDs or selected-phone identity. A lone camera or unstable census does not establish a shared controller, bandwidth, actual endpoint ownership or fault cause. No device interface is opened.
- H6: ручной тест реальной USB-диагностики PnP без открытия устройств; только агрегированные счётчики и категория связи. Совпадение выбранного телефона и физического датчика не выводится.
### Exact archive readback (J5)

- The portable package writer now records size and SHA-256 of every byte sequence sent to the ZIP writer, then streams every archive entry back and checks exact ordered names, length and digest before the atomic output link. A self-consistent ZIP with valid internal CRC but different payload bytes is rejected. Tests cover wrong same-length contents, short contents, changed ordering, and no published/temporary ZIP on verifier failure. This does not claim signed source provenance or successful device installation.
- J5: перед публикацией локального ZIP упаковщик проверяет каждый архивный файл по размеру и SHA-256, а не только по CRC. При несоответствии итоговый ZIP не появляется, временный удаляется.
### Isolated D3D11 stereo downscale (H2)

- Private default RGBA8 UAV candidate samples only the selected source eye with exact area weights and linear-light sRGB filtering. Actual synthetic hardware run checked 2,691,984 pixels over four even sizes, at most one UNORM count from CPU oracle; solid-eye and black fixtures exact. Preflight checks current declared geometry/owner, same device, typed UAV, epoch and key; the helper does not obtain a real peer ACK or a downstream completion fence. Windows regular test compiles HLSL without a device; hardware readback is test-only. No encoder, receiver, HDR/DV, runtime or latency claim.
- H2: реальная вычислительная шейдерная обработка синтетических стереокадров в отдельной GPU-текстуре; 2 691 984 пикселя, максимальная ошибка 1 шаг UNORM, глаза не смешиваются. NVENC и рабочий поток не изменены.
### Isolated encoded stereo downscale and handset metadata (H2)

- The test-only build of `consumer.cpp` with `/DVRFUSION_TEST_DOWNSCALE` uses one private RGBA8 compute output per producer slot and consistently registers/encodes 1440×720. The explicit test flag is restricted to 127.0.0.1, SDR CBR, 60/90/120 FPS, five seconds; the normal build rejects it. A synthetic producer holds the source key through encode completion; a failure after dispatch abandons the generation rather than returning a potentially in-flight surface. No actual phone ACK or live geometry negotiation is claimed. The independently decoded hardware fixtures passed both H.264 High and HEVC Main: 200 frames each, 120 green/blue, 20 black/black, 60 blue/green, correct new IDRs at the epoch boundaries and unchanged BT.709/sRGB SDR. No running VR session or device was required. The same private loopback fixture also passed 90/120 target FPS for both codecs on RTX 5060, with 290 frames each at 90 (180/20/90 scene/black/wake), 380–381 each at 120 (240–241/20/119–121), zero producer ring drops, and measured scene-rate windows around 90.8 and 119.8–120.9 FPS. All frames decoded to the expected SDR geometry and new-epoch IDRs. These are solid-eye synthetic fixtures, not a game performance benchmark.
- The Android explicit local codec metadata dialog includes independent 1440×720 SDR H.264/HEVC candidate rows. These are vendor-advertised capability and rate bounds only, not selected-session ACKs, measured decode FPS, or permission to change resolution. Legacy GET_STAT/wire capability strings and existing default stream geometry remain unchanged.
- H2: в изолированном тесте NVENC подтвердил 1440×720 для H.264 и HEVC, 200 кадров каждого формата, смены эпох с IDR. В Android добавлены локальные строки заявленной поддержки 1440×720; рабочий поток не меняется автоматически.
- H2 manual hardware decoder gate: standalone `tools/diagnostics/H2DecoderProbe.java`, Android SDK 34/D8 API29, generated SDR 1440x720 120-AU fixture per codec. Real handset AVC and HEVC independently decoded 120/120 frames into YUV ImageReader Surface, exact crop and timestamp set, EOS. Screen remained asleep; no application, live stream, mic, or negotiated wire size. The opt-in high-rate probe also decoded the first 120 actual scaled native NVENC scene AUs per codec at 90 and 120 target rates on the Redmi Note 11 Pro: AVC 870/825 ms and HEVC 792/676 ms respectively, exact frame/image/PTS counts and EOS, no screen wake or APK change. These elapsed batch-decode times exclude codec initialization and do not establish paced rendering, panel refresh, real-game throughput or glass-to-glass latency. See [stereo downscale fixture](../tools/native_nvenc/stereo_downscale_plan.md#isolated-android-decoder-fixture-manual-hardware-test).
- **Native session integration, dormant by default:** the ordinary consumer now has an internal SDR-only selection seam with an explicit request and a current decoder acknowledgement from a future trusted coordinator. Dimensions for initialization, aspect, registration and pictures share one plan, with per-slot private output and ownership/key/epoch/age checks before dispatch, submit and TCP fragments. Loss of exact evidence abandons the stream instead of silently reverting to full size. The ordinary CLI still cannot construct an ACK; default output remains 2160×1080. The isolated test macro alone supplies synthetic evidence. CPU/mock and normal compilation checks are not a physical GPU run or a negotiated Android decoder path.
- **Внутренняя интеграция H2 пока выключена:** обычный consumer принимает только явное внутреннее SDR-разрешение с актуальным ACK будущего доверенного координатора. Один план задаёт размеры NVENC и приватный выход слота; проверяются владение, ключ, эпоха и свежесть перед этапами. При отзыве поток прекращается, а не переходит незаметно на полный размер. Обычный CLI не активирует H2, 2160×1080 остаётся стандартом; синтетический ACK только в тестовой сборке. CPU/mock и компиляция не доказывают работу с реальным декодером.

### Windows worker scheduling (L2, manual opt-in diagnostic)

The Kinect worker uses `thread_worker_schedule_win.h` and the existing pure
`thread_priority_policy.h`; ordinary driver behavior is unchanged. The manual
Windows fixture `tests/test_thread_worker_schedule_win.cpp` can be built with
x64 MSVC C++17 `/W4 /WX /O2 /EHsc /I driver_vrfusion/src`. Run only as a separate
process with short-lived owned worker threads. It makes no system-wide changes,
does not open Kinect/SteamVR/audio, and does not change affinity or process
priority. The OS may decline any scheduling request. The fixture reports the
actual calls and query results, checks no operations for OFF and forbidden host
roles, and verifies MMCSS reversion and fallback priority restoration. EcoQoS
ends with thread termination; do not reuse that worker for unrelated work.

Actual Windows test: Games and Pro Audio registration and reversion both
succeeded, every requested EcoQoS call succeeded and read back with execution
speed control bit set and the requested state, video left MMCSS disabled,
preview changed priority to BelowNormal and restored Normal. OFF and host-role
checks made no mutations. Six workers completed. This proves OS acceptance and
cleanup in an isolated test, not scheduling latency, game FPS, active Kinect
quality, power savings, or a recommendation to enable the production opt-in.

### P5 SDR contrast fixture on a real GPU

`tools/native_nvenc/test_sdr_luma_contrast_gpu.cpp` is a manual D3D11 hardware
fixture, built with x64 MSVC C++17 `/W4 /WX /O2 /EHsc`. It creates a private
hardware device and synthetic RGBA8 textures, dispatches the exact compiled
P5 shader and reads back only test output. The full 2160x1080 and 1440x720 masked
patterns, 130x67 partial workgroups, and disjoint flat eyes were byte-exact to
the CPU reference (3,387,020 pixels). Independently checked every pixel for
identical RGB shift, exact alpha, local luma extrema, delta cap, and seam
isolation. Seven additional exact-copy cases covered disabled, stale, HDR,
standby, both halves of a 64-bit generation mismatch and black (60,970 pixels).
Total 3,447,990 pixels, zero maximum UNORM error. This validates the shader on
one real hardware device, not optical readability, p99 encode cost, NVENC VBV
impact or a live consumer; the fixture by itself did not enable the effect.

### L4 actual raw PiP handoff evidence / Фактический сырой PiP

In Kinect settings, selecting Picture-in-picture displays whether the latest successfully completed existing raw RGBA phone-pipe write actually contained the camera image or omitted it, rather than treating camera acquisition readiness as composition. The tag is captured with the immutable composed frame, consumed only after a full successful byte-stream write against the same selection generation and awake epoch. Standby, selection changes, loss/failure, reconnect, native path and stale receipts retire the display. Local STAT contains a bounded numeric presence/age receipt only. This is precomposited SDR source evidence, not proof of HDR conversion, separate camera plane, encoder or phone display. Native VGS2 continues to reject camera composition, and the raw fallback remains unchanged. L4 needs an independently owned camera plane and explicit separate session before native HDR color composition.

В настройках Kinect режим «картинка в картинке» показывает, была ли камера действительно добавлена в последний полностью переданный сырой RGBA-кадр или отсутствовала, отдельно от готовности камеры. Метка привязана к тому же неизменяемому кадровому буферу, поколению выбора и активной эпохе. При ошибке, переподключении, смене режима, ожидании, переходе на native или устаревании подтверждение исчезает. Локально передаются только наличие и возраст; это не подтверждение HDR, отдельной плоскости камеры, кодирования или показа на телефоне. Обычный видеопоток не меняется.

### L4 independent shared atlas and P010 (manual hardware fixture)

The separate experimental source contract is a single 2160×1560 RGBA8 keyed texture with the scene in the top 1080 rows and the 640×480 camera in the bottom-left region. The writer clears all unused pixels, applies the existing independent eye shift to the scene and uploads camera bytes separately, under a caller-owned key. The consumer validates the exact resource, scope/generation/sequence/epoch/QPC and fresh camera selection before using BOTH fixed PiP rectangles and the base HDR10 PQ conversion into actual P010 UAV planes. Standby black must contain no camera receipt; a scene with missing/expired camera evidence is refused, not silently unweighted. This preserves opaque nearest-neighbor camera geometry and the existing 2-pixel border. Both layers use synthetic sRGB/full/BT.709 or an explicitly declared legacy assumption; real physical HDR input is not claimed. Source/consumer ownership and key handoff for a production session are still NOT wired; ordinary VGS2 excludes camera. No default-path, HDR10+, Dolby Vision or H2 changes.

The strict pure contract runs in Windows and Linux CI; the D3D11 fixture is compile-only in CI. The manually runnable test creates two D3D11 devices on the same adapter, shares an unnamed NT-handle keyed atlas within the test process and reads an actual P010 texture after the shader. It validates complete atlas bytes including black padding/standby, rejects wrong resources/planes and invalid scope, compares both eye regions and every Y/U/V value against the independent CPU reference derived from the existing geometry. No window/SteamVR/phone/camera/encoding/physical HDR display; no production enablement. Run only on an idle authorized GPU.

### L4 GPU PiP color reference (manual fixture)

`tools/native_nvenc/test_sdr_pip_color_preview_gpu.cpp` is an isolated D3D11
hardware fixture for the existing L4 HLSL shader. Build with x64 MSVC C++17
`/W4 /WX /O2 /EHsc`. It uses generated RGBA8 scene/PiP pixels, private typed
integer Y and UV textures, and test-only readback. 31 cases covered SDR10,
PQ, HLG, both SDR transfers, full/limited ranges, BT.709/BT.2020 primaries,
80/203/400-nit hypotheses, variable alpha, left/right aligned PiP, zero alpha,
external overlay and a full 2160x1080 frame. 3,915,000 10-bit Y/UV code values
matched the CPU reference within one code step (3,657 differed by one; all
others exact). All untouched pixels and co-sited chroma blocks were byte-exact
against the corresponding GPU no-PiP baseline. Invalid metadata was rejected
before dispatch; four shader invalid output/size cases preserved sentinel
textures and four invalid PiP geometry cases copied the no-PiP output exactly.
No physical HDR display, dynamic metadata, NVENC or throughput claim. The
production preview is still OFF/non-wired; HDR10+ and Dolby Vision are not tested
as encoded composites and are rejected by this fixture.

### I5/M8 CPU BGRA fallback

The CPU fallback now uses `CopyStereoBgraAsRgba` to crop/pad/shift each eye
and swap red/blue in one pass. RGBA retains the memcpy fast path; SSE2 on x64
uses bounded unaligned 16-byte chunks and the portable tail handles complete
pixels, preserving G/alpha. The raw pipe remains RGBA; unsupported formats,
letterbox/black behavior, camera PiP order, native GPU path, encoder matrix,
ABI and wire geometry are unchanged. `tests/test_stereo_bgra.cpp` runs in the
regular Windows/Linux suite. Fifty generated cases include unaligned pointers,
odd row pitch, crop/pad, tiny geometry, ±120 and clamped shifts, plus six invalid
inputs; compare every output byte to the old copy+swap and independent mapping,
including PiP and guard bytes. The manual `--benchmark` reports local CPU-only
copy time, not SteamVR/encoder FPS or glass-to-glass latency.

Actual Ryzen PC optimized x64 build, 16 warmups and 120 alternating pairs per
case (microseconds, median / p95): native 1481 / 1805 → 508 / 777; padded
1237 / 1417 → 455 / 524; shifted 1377 / 1644 → 606 / 779; narrow 1360 / 1676 →
526 / 690; cropped 1407 / 1692 → 680 / 846. All five median and p95 figures
improved in this synthetic run; CPU composition stage only. Strict MSVC driver
and stereo/contract tests passed; the installed driver and live video were not
changed or benchmarked.

### Native TCP backpressure fixture (manual, Windows)

The existing `tools/native_nvenc/test_consumer_network.cpp` executable accepts an
explicit `--stall` option after its normal CI checks. This uses the production
`Consumer::send` method with a private stack state, ephemeral IPv4 loopback
sockets, fixed synthetic bytes and no GPU mapping or encoder. It verifies:

- A reader pause of 300 ms delivers the entire 256 KiB payload byte-for-byte.
- A peer that stops reading triggers the existing native send timeout, rather
  than reporting successful delivery.
- A generation-local epoch change during a partially sent payload requires
  transport restart; the prefix is never reported as a completed access unit.

The `--trickle` case demonstrates partial progress is not a new timeout budget.
The native consumer now starts one monotonic 500 ms budget per AU and sets
each blocking send's socket timeout to the remaining rounded-up milliseconds.
A timeout aborts transport with the established `TCP send failed/timeout
stage=send WSA=10060` category; a partial AU is never resumed. The next AU gets
a fresh budget even if the previous socket timeout was shorter. Windows
scheduling can overshoot the nominal bound. In the slow-reader fixture the
old per-call policy delivered 512 KiB in 1524 ms; the new policy aborted
in 512–515 ms with an exact 256 KiB received prefix. A 300 ms stall still
delivered all bytes for two successive AUs. Epoch-change abort and a
non-reading peer remain covered. This timing-dependent probe is opt-in,
not executed by normal CI; no physical network or hard real-time guarantee,
and no system or global network setting is changed.

### H.264 stereo QP map preview (offline candidate)

`tools/native_nvenc/h264_qp_preview.h` models a fixed 2160×1080 SDR H.264
macroblock grid (135×68, 9180 signed bytes). It requires explicit opt-in and
verified per-frame geometry with matching nonzero scene epoch and sequence,
two source-eye centres and the applied outward pixel shift. Invalid/unknown
geometry produces an all-zero flat map. The seam-crossing macroblock, shifted
black padding and blocks touching it stay neutral. Central −3, outer +2 and
middle 0 are experimental QP deltas, not a bitrate or visual-quality result.
The pure test covers all 241 legal shifts and 11 fail-closed cases. The original
fixture did not include a production caller or NVENC configuration change; HEVC CTB size, HDR/10-bit,
downscaling, actual optical calibration and production VBV parity are intentionally
not inferred.

Manual Windows NVENC A/B: compile `tools/native_nvenc/test_h264_qp_nvenc.cpp` as
a separate executable with the pinned SDK header, C++17 and d3d11/dxgi libraries.
Run it with `--isolated-hardware-test <empty-stage-dir>`; repeat in another empty
stage with `--delta-first` to reverse order. It writes only two short synthetic
H.264 streams, using the same private RGBA texture pattern, 2160×1080, 120 frames,
60 Hz nominal, 12 Mbps CBR, GOP 15, one-frame VBV and no AQ/lookahead. It requires
actual initialization and every NVENC output, not an emphasis-capability proxy.
Analyze the paths with `python -B tools/native_nvenc/test_h264_qp_quality.py
--stage <stage> --ffmpeg <ffmpeg.exe> --ffprobe <ffprobe.exe>` (NumPy needed).
The decoder verifies codec geometry/colors, 120 complete AUs/frames and compares
the synthetic luma pattern in the centre/middle/outer MB regions without writing
raw frames to disk. A tested RTX 5060 produced byte-identical results on repeat
with reversed order at 12 Mbps: centre +1.18 dB, middle -0.01 dB and outer -0.79 dB relative
PSNR changes, encoded size -0.06% (12.046 vs 12.038 Mbps nominal). With the optional --24mbps fixture the centre improved +2.45 dB, middle +0.73 dB, outer -0.20 dB, and total bytes -0.38% (24.027 vs 23.936 Mbps nominal). This is one
synthetic pattern and one device; per-frame p95 bytes increased, and neither
actual VBV conformance nor game readability, live shift evidence, glass optics,
phone decoding or HDR/HEVC support is established. The manual path stays off
in normal CI and production.

### R4 focus zoom image preview (manual D3D11)

`tools/native_nvenc/test_focus_zoom_gpu.cpp` is a private synthetic RGBA8 D3D11
compute fixture for the existing R4 still-preview policy. The candidate packs
only a fresh matching scope, sequence, scene epoch, SDR format and source size;
unknown or unsafe input cancels the hold. The shader maps output pixels around
separate per-eye crop centres with bilinear loads clamped within each eye, and
copies the original image exactly on a disabled or rejected same-sized input.
The shader has a no-write guard for mismatched texture dimensions; a live
caller must avoid dispatch in that case.
The fixture compared 3,378,310 active pixels at 2160×1080, 1440×720 and 130×67
against an independent double-precision oracle (maximum 1 RGBA8 code value),
and 6,817,590 bypass pixels were byte-exact. No production caller, SteamVR input
binding, lens/IPD calibration, HDR, NVENC, latency or subjective readability/
comfort result. Source sequence/scope evidence here is constructed by the
fixture, not an authenticated live render receipt.

### F8 private DS-field diagnostic (manual, not enabled in the stream)

**Optional production IMU socket hint (off by default).** In Android Settings,
enter the exact private IPv4 PC address beforehand, then choose **Request for
next manual Start**, close settings and press Start within 30 seconds. The
local gesture is one-shot and in-memory; address edits, backgrounding, stopped
or superseded starts revoke it. An exported service intent or PC launcher
cannot request the hint on its own. Only the newly opened manual KVRI UDP
socket attempts traffic class 184 (EF); failed set/readback remains best
effort, and the next different route uses a fresh unmarked socket after the
attempted socket is closed. If the replacement cannot be established, the
tracker stops rather than reusing the attempted socket across peers. No
system/router/firewall change, additional datagrams, video/command socket
change or automatic retry. The Settings receipt is the local socket readback
at creation only, never on-wire DS marking, delivery guarantee or latency
measurement. Actual phone/PC path proof remains unverified.

**Опциональная подсказка для IMU-сокета (по умолчанию выключена).** Введите
точный частный IPv4 ПК, в настройках Android выберите запрос при следующем
ручном старте, закройте настройки и нажмите «Старт» до истечения 30 секунд.
Смена адреса, уход в фон, остановка или вытесненный запуск отменяют разовый
запрос. Внешний Intent и PC-запуск не активируют подсказку самостоятельно.
Только новый UDP-сокет KVRI запрашивает класс 184 (EF); при смене адреса
прежний сокет закрывается, новый не маркируется. При недоступной замене
трекинг останавливается, а не переиспользует прежний сокет. Локальный ответ
сокета не доказывает маркировку в сети или улучшение задержки. Нет изменения
системы, роутера, видео, команд или формата и числа пакетов; реальный сетевой
маршрут не проверен.

Compile `tools/diagnostics/f8_dscp_receiver.cpp` with x64 C++17 and `ws2_32.lib`.
The receiver binds only an explicitly chosen private local IPv4, an exclusive
ephemeral port, and accepts only 400 synthetic 64-byte sequence packets from
an explicitly supplied private sender IPv4 with the matching 16-character
nonce. `IP_RECVTOS`/`WSARecvMsg` samples the received DS field; missing ancillary
evidence is counted separately. It stops after 12 s. Use a new private stage and
`receiver <PC_PRIVATE_IP> <SENDER_PRIVATE_IP> <HEX_NONCE> <READY_FILE>`.
A same-PC control supplies the PC address for both IPs and invokes
`python -B tools/diagnostics/f8_dscp_control.py <PC_PRIVATE_IP> <PORT> <HEX_NONCE>`
with the port from the ready file. For an explicitly authorized idle Android
10+ handset, compile `F8DscpProbe.java` with SDK34/D8 API29, use a temporary
`classes.dex` and `CLASSPATH=<temporary>/classes.dex app_process /system/bin
F8DscpProbe <PC_PRIVATE_IP> <PORT> <HEX_NONCE>`. Clean up the temporary files.

On Windows the same-PC control produced 200/200 received TOS 0 and 200/200
received TOS 184 (EF), no duplicates, in two runs. Android accepted temporary
socket traffic-class requests 0/184 and reported the matching readback, sending
400 synthetic packets; no matching Wi-Fi packets arrived at the PC's test port.
That negative result does not identify a firewall, router or routing cause, or
prove the markings reached the network. The handset remained asleep; no
production IMU packets, global QoS, firewall, router, audio, APK or system
configuration changes. Do not silently enable DSCP or loosen system rules based
on this diagnostic.

### Android reference-chain recovery (A2/G5)

The complete HEVC AU assembler rejects a continuation whose VCL NAL type
is different from the first slice, even when the first slice was an IDR. An
abandoned header-only AUD is a discontinuity; its parameter sets cannot be
pooled with the subsequent AU. Header-before-first-AUD legacy order remains
supported. Existing IDR/config recovery rules and original byte ordering apply.

For direct playback only, omit a syntactically complete two-byte AVC AUD
(type 9): the Annex-B reader has already consumed its boundary. This optional
unit must not exhaust the codec input pool. Exact header and RBSP trailing bits
are checked even before codec detection; SPS/PPS, SEI, slices, malformed AUD,
and all complete-AU/Dolby bytes retain their original handling.

For direct codecs during startup only, input misses retain the same NAL and
retry in 10 ms slices, draining between attempts. The startup allowance is
one 250 ms monotonic window per codec measured from its first actual NAL input
attempt; it is not renewed per NAL, and the normal 20 ms wait is restored
once the first output is submitted or the window expires. A pending attempt
may finish its existing bounded wait; vendor calls already entered cannot be
preempted. Stop and a terminal timeout still retire ownership as before.

For the ordinary per-NAL decoder path, an Annex-B loss, input-buffer timeout,
an unavailable/too-small input buffer, or an eligible transient/recoverable
MediaCodec input/output error now retires only that TCP peer rather
than dropping arbitrary reference bytes and silently continuing. On the codec
thread the session discards the rest of the affected chunk and any queued
old-peer bytes, revokes the exact accepted socket, wakes its NIO selector and
closes the old codec (including any held input). No synthetic empty buffer is
queued. The listener remains owned by the receiver thread; a new peer is
opened only after its EOF/CONNECT ownership barrier. Already-entered native
render calls cannot be recalled. The complete-HEVC/Dolby recovery paths retain
their separate IDR/config gates and same-peer recovery. Nonrecoverable errors
still stop the session. Host regression checks cover all 256 pairs of
defined HEVC VCL types, every split through a malformed synthetic stream,
abandoned AUD, peer retirement with queued old data after input loss or
recoverable codec input/output failure, exact socket/selector
wake and a second independent localhost socket. SDK34 source compilation
and host tests pass; actual on-device loss/reconnect behavior and latency
remain to be validated for transient MediaCodec exceptions. On one Redmi Note
11 Pro, real 2160x1080 NVENC AVC and HEVC 30 FPS synthetic streams (165 frames
per peer) each passed intentional parser overflow, old socket closure, fresh
peer and resumed Surface submissions through frame 240, with zero observed
input timeouts. This proves that synthetic transport/reconnection case, not
physical optical output, live game latency, or other codec/device behavior.
At 60/90/120 FPS on the same Redmi, 360 generated NVENC frames per peer
and two peers per codec/rate passed the synthetic parser-overflow/reconnection
test after the startup wait change, with no observed input timeouts and
resumed submission counters through frame 600. This is not a measurement of
physical display FPS or game latency. No new stream setting is enabled.

#### Manual real-phone direct video recovery probe

From the repository root, an operator may explicitly select the **sole USB**
ADB device, confirm it is idle and the display is awake, and supply the SHA-256 of the APK already
installed for Android user 0. Replace both quoted placeholders. The probe
refuses an asleep or ambiguous display before launch; it does not wake or unlock it. It
never installs an APK, selects another device, starts tracking or captures
microphone, screen, camera or game content.

```powershell
python -B tools/diagnostics/direct_video_reconnect_probe.py `
  --adb .\platform-tools\adb.exe --ffmpeg .\ffmpeg.exe `
  --device "USB_DEVICE_SERIAL" --expected-apk-sha256 "APK_SHA256" `
  --codec h264 --fps 60
```

Supported rates are 30/60/90/120 and codecs `h264`/`hevc`. It generates a
bounded solid-color 2160x1080 NVENC fixture, launches only the idle selected
app, opens an ADB-assigned localhost forward, verifies normal submissions,
intentionally overflows the Annex-B parser, checks the old socket closes and
then checks resumed submissions on one fresh connection. Reports contain only
numeric counters and fixed reason codes, not a serial, private path, raw video
or raw logs. The forward and app are stopped only when their original identity
still matches; an uncertain cleanup is a failure, never an excuse to stop a
replacement. If launch/forward ownership is uncertain, check the device and
remove only the test-owned resource manually. Do not use the test with an active
VR session or during gameplay. Native transient `MediaCodec` exceptions, full
frame delivery, actual scanout, physical optics, app display FPS, and live
latency are not proven by a PASS. Offline unit tests are available via
`python -B tests/test_direct_video_reconnect_probe.py` (no device required).

#### Desktop telemetry receipt order

Desktop driver status receipts are considered unknown when the UI's poll
instant precedes the receipt. This applies to liveness, manual yaw readiness,
floor/obstacle/FBT diagnostics and pipe/GPU delivery statistics. The existing
age/expiry limits still apply at and after the receipt time; a future sample
must never be treated as a measured zero-age observation.
#### Manual real-phone idle display flag probe (E3)

The sibling `tools/diagnostics/display_idle_probe.py` accepts the same explicit
`--adb`, `--ffmpeg`, `--device` and `--expected-apk-sha256` arguments, without
`--codec` or `--fps` (fixed synthetic AVC 60 FPS). It observes only the visible
VRFusion MainActivity window's `KEEP_SCREEN_ON` flag. Expected state sequence:
idle listener OFF, connected without video OFF, new decoded output ON, stale
output while the original TCP socket demonstrably remains open OFF, fresh peer
output ON, and disconnected OFF. Unknown window or ownership, stale evidence,
failed cleanup or insufficient real output is a failure. No Android settings,
lock state, actual display timeout, microphone, tracking, camera or raw screen
content is modified/read for this test. A pass establishes window flag policy,
not physical screen-off timing or OLED wear. The same selected idle-device and
cleanup precautions as the direct reconnect probe apply.

Offline parser/peer evidence tests: `python -B tests/test_display_idle_probe.py`.
### Asynchronous receipt freshness

A receipt timestamp later than the current observation is not fresh evidence.
The phone HDR capability cache and VRChat sample hide future receipts; an exact
FBT preview reply may be kept privately until its receipt time is reached, but
must not be displayed beforehand. An uncertain future driver binding, including
an apparent unbound receipt, keeps phone selection locked and does not authorize
a phone control address. These host regression tests do not establish hardware
capability, optical calibration, or actual routing on a connected device.

### Android display-control response scope

The read-only `GET_DISPLAY_CONTROLS` query now uses a fresh connected UDP socket
per poll, a 180 ms request deadline and up to 16 receives. It ignores other
source ports, malformed and full-buffer replies; each receive restores packet
capacity. A response carries one immutable state, peer, session generation and
request/receipt time. Publication and selection reset share the service lock;
UI placement, applied shift and camera-ready display consume a single sample
per observation. The 1.5 s validity window starts with the request, never with a
late response. The loopback test exercises short junk, unrelated-source and
full-buffer replies before a valid response; it does not prove authenticated
UDP, physical camera imagery, or actual phone/SteamVR operation.

### VRA1 control and status deadlines

Android validates each playback packet's modulo-32 sequence and strict 2500 ms
CONTROL freshness under the queue monitor, including packets discarded while
muted. Waiting for the lock consumes that interval; a future or exact-deadline
receipt is not current. On PC the independent STATUS timeout is also strict:
check before receiving, each decoded packet, and before rendering or sending.
A late STATUS cannot re-arm a dead session. Host protocol tests cover deadline,
backwards time and sequence rollovers. The native TCP integration uses synthetic
PCM only; these tests do not establish physical capture/render accuracy.

### Inconsistent phone-binding responses

The Control Center accepts compatible legacy status with a canonical bound IP,
or an empty IP for an unbound route. If present, `LEFT_MS` must be canonical
and agree with the bound state. A recognizable malformed session response is
not evidence of an idle route; the fault persists across lost polls until a
valid route reply or driver loss. The UI shows an explicit warning. New phone
commands, target changes, and measured route use are blocked meanwhile.
Independently verified ADB and explicit-idle phone settings now use a separate
500 ms binding-only permit, revoked on binding/reselection and rechecked by the
existing transport worker. It does not grant optical/profile authority. No
already-entered network syscall is recalled.

The deliberately copied schema-1 diagnostic JSON additionally includes a fixed
`phone_binding_evidence` value: `bound`, `unbound`, `inconsistent`, or `unknown`.
It is captured under the current shared-state lock at click time; bound/unbound
require a non-future driver receipt at most 2 s old. Inconsistent is the
latched malformed-route fault, not a device-failure diagnosis. This field never
contains an address, serial, epoch, token or timestamp, and is not proof of
phone reachability or tracking liveness. No automatic clipboard or upload.

For exclusive-primary sessions the current snapshot also includes the fixed
`exclusive_primary_retirement` state (`not_requested`, `pending`,
`verified_retirement`, `unconfirmed`, or `manual_acknowledged`). No session nonce
or device identity is copied. The Android Settings diagnostic button copies
`local_session_occupancy` (`inactive`, `active_or_requested`, `settling`,
`unknown`) with `remote_retirement_proof: false`. Local phone idle is only a
manual checking aid and cannot substitute for the PC launcher receipt. Both
exports require an explicit clipboard action; no automatic sending or upload.

Local port snapshots also retire their result/in-flight publication on a
regressed monotonic observation clock, matching the firewall and USB readers.
The original worker keeps its slot until actual completion; catching up does
not restore an expired result, and another explicit read is required.

Each desktop `GET_STAT`, `GET_PAD`, and overlay `PING` now uses a separate
bounded local connected UDP query instead of draining a shared socket without
limit. Wrong-prefix, full-buffer, non-ASCII and late replies are rejected.
`STAT` age is conservatively based on request start; missing or inconsistent
pad status is neutral instead of retaining old slot/mask. Host loopback tests
verify fixed response boundaries and separate sockets. Legacy UDP still has no
cryptographic correlation; these checks do not prove physical device liveness.

### C1: Android software VSync callback sample
In the idle Android Settings window, select **Measure callbacks**. The local
one-shot observation collects 61 Choreographer frame timestamps (60 intervals),
bounded by 3 seconds of monotonic elapsed time. It reports median-derived
callback cadence, median interval, and nearest-rank p95 absolute interval
deviation from the median. Duplicate/regressing timestamps, unqualified
intervals outside 1–250 ms, or timeout yield no result. Closing, losing focus,
backgrounding, losing the visible idle scope, or cancelling retires the callback
and timeout and clears the result. No frame timestamps leave the phone; nothing
is stored, sent to the driver, or applied to the display. This is a software
callback observation, not physical refresh/scanout, panel latency, or live PLL.

### N2: configuration compatibility and local profile publication
Control Center writes schema_version 1 into UI, stream and window JSON.
Unversioned, recognized flat legacy objects (including UTF-8 BOM) remain
readable; an ordinary confirmed save writes the current schema. A malformed
object, duplicate field, unsupported schema, unknown member or incompatible
field type is not loaded or overwritten. Nonfinite numeric values in a legacy
object are ignored by the existing per-field read policy and prevent writing
over that object. The UI uses defaults when the file is ineligible; a failed
save is reported by the normal writer completion. Preserve the file and
resolve incompatibility before saving; do not delete it automatically.
The launcher also recognizes only the bounded flat stream profile; invalid
profiles are ignored with the existing default warning. Existing saved bytes
are compared again before atomic publication to detect ordinary competing
edits, not hostile path races. No new backup copies are generated.

The device-pair optics catalog verifies the full staged bytes through its
owned handle before replacing the current catalog. Truncated, modified or
extended staging content is refused even if the write returned success; the
previous catalog and its single inline rollback remain intact.

### B2: selected raw Kinect joint shadow diagnostic
Refresh **Kinect SDK diagnostics** in Control Center to request the separate
loopback-only `GET_JOINT_CONFIDENCE` snapshot. The driver monitors the exact
selected raw SDK skeleton before smoothing, coordinate conversion and mirrored
role changes. The fixed 20 SDK-order joint categories are M (new accepted tracked
measurement), H (held synthetic), R (reacquiring synthetic), L (lost). It rejects
duplicate/regressing SDK source timestamps and receipt clocks, lost/foreign
selection, sensor/tilt/mode retirement, and unavailable or stale samples. The
consumer accepts only a complete category-only reply with software age plus
request round-trip below 150 ms, displayed as a short-lived diagnostic sample,
not simultaneous with unrelated SDK statistics and not live FBT poses.
No body IDs, raw positions, bone-ratio calibration or output pose changes are
sent; no velocity prediction, real accuracy, or physical occlusion proof.

### N5: owned native adapter diagnostic
The native consumer captures the producer adapter key with its generation and
rechecks that key at the existing ownership guard. The enumerated NVIDIA
adapter must match the producer and the actual created D3D11 device is checked
again before opening shared textures. Any drift fails closed; no system GPU
preferences or cross-adapter zero-copy are introduced.

Only a complete successful enumeration for the still-current producer can
produce the fixed 200 (no NVIDIA adapter) or 201 (adapter mismatch) marker.
The launcher forwards a classified reason only after the same owned native
child emits the complete stderr marker and matching failure reason, exits
with code 1 before activation, and was not cancelled or deliberately switched.
The reason is scoped to the owned launcher and cleared before its next native
attempt or on stdout/owner retirement. Control Center and its explicitly
copied diagnostic snapshot show it as the **last native adapter failure**,
independent of the observed driver delivery path. It is not proof that the
fallback is operating or that a physical GPU is absent. No LUID, device name,
raw failure detail or adapter ID is exported.

Actual read-only DXGI enumeration can include logical/software adapters; the
count is not a physical GPU count. A synthetic match/mismatch against that
enumeration is only an identity-classification test, not a live encoder
capability or a verified SteamVR producer selection.

### J2: confirmed native device loss

Only DXGI DEVICE_REMOVED, DEVICE_HUNG or DEVICE_RESET from a failing D3D
operation or the owned D3D device's removal reason establishes this diagnosis.
NVENC errors, mutex timeouts and missing fresh frames alone stay unclassified.
On confirmed loss the consumer abandons its resource generation and retires
only its exact owned producer claim. In-flight or uncertain resources are not
returned to the producer; failed unmap or non-S_OK key release also stops
per-resource cleanup. The launcher accepts the exact matching stderr marker
and failure reason only from its owned, exited child after stderr is drained.
It stops the session without trying raw FFmpeg or a native retry on that
generation. The existing nonce-scoped terminal diagnostic reports 202 after
cleanup; cancellation or planned transitions do not claim this diagnosis.
Synthetic tests do not reset a real GPU or establish live recovery performance.

### M4: producer ring key retirement

Only S_OK from AcquireSync owns a keyed texture; WAIT_TIMEOUT is the only
recoverable non-acquisition. A source acquisition or query failure other than
the explicitly supported no-key path or genuine timeout, or any non-S_OK key
release, retires the producer generation. After an uncertain source operation
the producer does not attempt another key return. When a genuine timeout or
epoch change can safely roll a ring slot back, a non-S_OK rollback also retires
the ring. Frame publication still occurs only after the output key transition
succeeds. The hardware fixture now retains its consumer PID upon retirement
and signals heartbeat zero, matching the real single-use owner contract.
The shared VGS2 ABI, dimensions, format and slot count are unchanged; synthetic
key-result and mapping tests are not a physical GPU recovery test.

### N4: Android visible video and sensor retirement

The Activity now retires its exact video worker on pause, even if Android
retains the Surface, and on an observed noninteractive screen. This cancels
the owned receiver/decoder generation without blocking the main looper,
changing the remembered video request, or stopping independent IMU tracking.
A resume, interactive screen or regained focus starts only a fresh eligible
worker with a valid Surface and an existing video request; an explicit Stop
remains a veto. Existing coordinator quarantine and peer/decoder generation
checks remain authoritative. Ordinary focused dialogs do not retire video.
The visible show-when-locked behavior and existing mic privacy gate remain
separate; screen-on never grants or re-arms mic approval.

A genuine screen boundary after a rolled-back sensor-rate change also retires
the prior sensor/timing epoch even when the actual registration already uses
the requested rate. It republishes a fresh epoch without another vendor
unregister/register or changing calibrated pose. Duplicate screen events
remain no-ops. Host fixtures cover exact video-start gates and stale delivery
epochs; physical lock/resume performance and phone-side video recovery have
not been validated by these host tests.

### N4: native Windows power-clock lifetime

The native consumer brackets a read-only unbiased interrupt-time sample
between biased uptime samples. The biased clock accounts for sleep/hibernate
while the unbiased clock counts working time (see Microsoft's
[interrupt time documentation](https://learn.microsoft.com/en-us/windows/desktop/SysInfo/interrupt-time)).
A validated cumulative bias increase over the conservative 250 ms threshold
is distinct from a regressing or unavailable clock; ordinary scheduling stalls
and invalid wide samples alone are not reported as physical sleep. The original
generation baseline is never silently rebased. A wide/unavailable read retries
up to three times, then retires the native attempt as uncertain.

Before key handoff, heartbeat, GPU completion processing and encoding output,
the consumer checks that lifetime. On retirement it abandons the generation
and retains only its exact claim cleanup; the launcher accepts the matching
owned-child stderr pair and failed exit, ends the session rather than falling
back or automatically rearming audio, and does not report DEVICE_REMOVED.
This is a native-consumer fence, not a complete raw FFmpeg or system-wide power
notification path. It neither requests system sleep nor forces a wake, and
does not establish any exact suspend timestamp or power-state attribution.
Host tests exercise synthetic clock samples and a real read-only awake clock
probe; no physical sleep/resume or live GPU/decoder recovery is tested.

The Windows launcher additionally owns a session-wide read-only clock fence
(Session_Power_Fence.cs) initialized only after acquiring the session mutex,
before any phone/IMU/audio ownership or encoder start. It uses the same
bracket, threshold, and original baseline as the native consumer, and checks
the lifetime before new commands, lease renewal, audio heartbeat, start and
each raw/native stream monitoring loop. The raw FFmpeg path is therefore
retired by the owning launcher too; no new encoder or audio lease is armed.
Terminal cleanup suppresses renewal but uses the original exact tokens and
known successful ADB-forward receipts for STOP/UNBIND/removal. A bounded
forward-create transaction is allowed to return its ACK before the check so
ownership is not lost during cleanup. The managed helper is included in the
portable PC payload manifest and exact updater whitelist. Host tests use a
synthetic clock transition during an isolated mock raw stream, not a physical
Windows power event. Already submitted native/OS work cannot be recalled;
the launcher policy neither wakes the system nor changes power settings.

### U5: owned peer retirement observation before encoder replacement

Modern clients advertise VIDEO_IDLE_V1=1. The selected PC can query
PC_VIDEO_IDLE with its exact live PC tracking token over the existing TCP
lease channel. This is read-only and does not renew the token, change codec,
close a socket, reset a decoder, arm audio, or stop independent manual
tracking. Invalid, foreign, expired, regressing and manual ownership is
denied. The Activity's current VideoWorker observes its actual listener and
accept/EOF barrier: BUSY on accept, IDLE only after socket retirement and
the synchronous EOF handoff is drained, UNKNOWN for an unavailable,
cancelled, replaced or uncertain worker. IDLE is an observation, not a
reservation against another client's future accept or proof of rendering.

After an owned encoder has exited and its cleanup completed, the launcher
waits at most 2.5 seconds before starting its replacement, requiring a fresh
matching IDLE response on a modern, explicitly supported owned session.
BUSY/UNKNOWN wait within the bound; refusal, malformed evidence or deadline
stop that session rather than resetting the phone remotely. Exact normal
lease renewal and the power lifetime fence remain independent. Old clients,
manual tracking and initial starts retain their existing behavior. Once
support is observed it is not silently downgraded on later missing status
fields. Host tests use isolated mock transports and a deliberately blocked
decoder EOF; no actual ADB EOF latency or physical decoder recovery is
claimed.

### I1: explicit N4/U5 terminal diagnostics

The existing correlated launcher `VRFUSION_DIAG_V1` terminal record has four
new additive catalog codes: 112 (Windows sleep-clock bias increased), 113
(power-clock evidence unavailable/regressed), 206 (owned video peer readiness
refused or invalid), and 207 (prior video peer retirement not confirmed by the
deadline). The managed clock fence emits 112/113 directly at its typed decision;
the native path does so only for its previously validated complete owned-child
stderr pair and failed exit. Neither is GPU removal (202). Code 206 requires a
refused/invalid readiness observation and 207 a bounded wait without confirmed
retirement, not proof of a stuck decoder. The terminal marker still requires
a failed exit, exact nonce, final complete stdout record and no cancellation.
The UI uses fixed bilingual hints and sanitized IDs; no tokens, endpoints or
raw errors enter the catalog export. No new automatic recovery is enabled.

### E5: opt-in camera observation high-water fence

The existing opt-in Kinect latency aligner now holds per-lifetime sample and
poll-time high-water marks. A regressing or invalid poll never makes a retired
camera sample eligible again. Repeated polls of one timestamp must carry the
same finite camera position and velocity; changed values, future or stale
measurements, and clock regression suppress translation compensation and its
Kinect residual velocity until a strictly newer admissible sample arrives.
Explicit owner/mapping/tilt generation resets retain their existing meaning.
The ordinary disabled path, independent IMU lever-arm, poseTimeOffset=0 and
configured geometric lead limits are unchanged. Synthetic host trajectories
and the extracted GetPose fixture are not physical motion, measured latency,
or proof of reduced prediction error in SteamVR.
The acquisition thread additionally checks independent strictly increasing raw
SDK source timestamps and PC receipt times before opt-in velocity derivation.
Duplicate/regressing SDK frames cannot receive a new opt-in velocity receipt;
base position/legacy paths and the separate B2 diagnostic shadow are unchanged.
The SDK source value is used only for ordering, never as a common clock or a
physical capture-time measurement.

### G2: bounded raw controller observation

The optional read-only stick wizard already budgets at most 200 ms between
observations. Its diagnostic receipt now also expires if more than 200 ms
elapsed from the beginning of the native read through validation, adoption,
preview or the explicit Start click, even when the separate 250 ms route
receipt is still current. The raw sample keeps its original immediate return
time; no delayed validation restamps it. The ordinary controller display,
XInput route, driver settings, physical input and persistence are unchanged.
This is a conservative host observation interval, not controller hardware time.

The route probe independently holds its UI clock high-water mark: an observed
regression retires its last receipt and any in-flight result while retaining
the worker slot until completion. A mapping command still uses the original
route lease deadline; the worker refuses sends before its explicit start or
at/after expiry, rejects ACKs timestamped before the entered send, and the UI
never saves a plan on a regressed clock or an ACK outside its start-to-adoption
interval. Readback remains informational only. No driver protocol or default
mapping changes; a send already entered at a valid boundary cannot be recalled.
The native route's quoted age now starts before XInput is entered. A read or
subsequent epoch-generation step that crosses its original 250 ms host window
is discarded before status/input/motor ownership is published; the old exact
route is retired and an observed loss takes the existing neutral rearm path.
Ordinary in-window mapping/ownership is unchanged. No physical input latency
or controller identity is inferred from this conservative host bracket.

### A6/T3/J6: native telemetry time-lifetime fence

The owned launcher stage and VRAM observations now share one host monotonic
clock high-water across encoder generations. An actual regressing read or
receipt clears and retires the stage/VRAM/advice families for that launcher;
a CLEAR/epoch change cannot revive the old data. Host clock sampling for
production records, dashboard reads, and explicit diagnostic copies occurs
inside the owned state lock, preventing queue/lock ordering from fabricating
regression. Existing source epoch/sequence and 2.5 s TTL remain unchanged.
Adapter startup classifications, independent audio capture reports and a new
launcher owner are separate. No runtime video setting, GPU, clock or power
state is changed; the result is diagnostic only.

### I4: cross-language owned video-idle loopback

The production service delegates the exact nonrenewing readiness query to a
pure Java seam, retaining its synchronized service monitor and real selected
peer callback. The helper validates the live owner before and after the
Activity/worker observation. JVM tests cover exact token/grammar, BUSY,
UNKNOWN, IDLE, expired/manual ownership, and expiry/peer loss during observation.
The existing Python lease suite additionally starts an isolated Java listener
on an ephemeral IPv4 localhost port. It uses actual TcpCommandLine framing,
PcTrackingLease, OwnedVideoIdleQuery and PeerIdleBarrier with synthetic service
and decoder events. Real PowerShell launcher functions renew the test lease,
parse the modern readiness capability, wait through BUSY/UNKNOWN/IDLE (or
stop on exact expiry/DENIED with code 206), then send exact-token STOP. No
real Android, ADB, codec, SteamVR, microphone or system settings are touched;
this validates the host language boundary, not a physical EOF or decoder.

### N4/K7: lease mutation clock bounds

The native selected IMU lease now rejects a Bind/Renew/Unbind mutation on a
clock older than the last successful grant, and guards unsigned TTL addition
before publishing an owner or renewal (including staged handoff commit).
Authoritative expiry samples time under the driver mutex; a regressing
current clock retires that owner. Historical packet receive timestamps remain
scoped to the original binding start, not the later same-owner renewal, so
late processing of a legitimate same-owner packet need not falsely expire
its lease. The independent Java audio offer similarly bounds initial/renewal
time and rejects stale mutating renewals and one-time connection claims;
a stale watchdog/read must not revoke a newer valid offer. PowerShell's IMU
and phone/audio renewal paths reject a regressing stopwatch before further
sends or accepting an ACK, retaining exact-token cleanup. No new remote
command, token output, automatic rebind, microphone re-arm or hardware tests.

The native driver now shares its exact local IMU command parser/response seam
with a bounded test process. The real driver still serializes expiry, command
and required reset under the original mutex before writing its ACK. The
separate I4 host test binds an ephemeral IPv4 localhost UDP socket, runs the
actual `ParseDriverCommand`/`ImuSession`/`HandleImuSessionControl`, and exercises
real launcher Bind/Renew/Unbind functions with a synthetic selected IP and
clock. It covers foreign nonce refusal, exact expiry and cleanup, and confirms
two required reset receipts in either successful or expired scenarios. Both
Windows/Linux CI register it; no SteamVR, Kinect, driver DLL load or packet
sent to a remote device is involved.

### G1: optional Kinect conversion budget chronology

The skeleton-work budget and auxiliary conversion gate use the same local
monotonic clock. Invalid duration measurements interrupt consecutive work
streaks; duplicate timestamps cannot count as new measurements. A regressing
clock cannot reset the tier or forget committed conversion spacing, and an
earlier auxiliary probe/commit is denied until the observation clock catches
up. The valid streak counters saturate at their decision thresholds. Only
the existing explicit reset/new sensor run discards that history. Skeleton
acquisition and pose publication remain ungated, as does the independent
depth radar path. The unit test covers clock regression, invalid samples,
duplicate/probe/commit boundaries and the largest representable tick; it
does not establish real Kinect frame cadence or latency.

The explicit Kinect SDK diagnostics refresh also requests
`GET_KINECT_BUDGET` on a separate local-only UDP socket. The independent
`KINECT_BUDGET_V1` reply exposes only the optional conversion interval
tier and age at receipt; unsuccessful/missing work, inactive sensor,
regressing time or age plus query delay of 150 ms or more remains unknown.
The displayed snapshot expires with the diagnostic scope (at most two
seconds). Older drivers remain compatible with the original diagnostics
query. No measured FPS, safety, pose confidence or performance claim.

### B3/R6: chronological local power and thermal observations

The per-dialog power advisory keeps receipt and sample high-water marks
independently of its resettable numerical thermal window. A clock rollback
cannot reintroduce an earlier warning or restart the evidence window at an
old time. A duplicate snapshot cannot produce a new numerical or categorical
OS warning; a fresh OS-critical or valid critical-temperature observation
still produces an immediate advisory. Invalid and stale readings do not
become new observations when replayed with another payload at the same tick.
The numerical governor's independent timestamp fence survives invalidation
until an explicit reset. Charging comparison similarly preserves chronology
when its baseline is cleared and rejects a replayed invalid snapshot.
These are local advisory-only tests, not thermal/load measurements, charger
capability detection or changes to device power management.
The Android snapshot worker also rejects an observed rollback between the
start, advisory reservation, API completion and final return, returning an
unknown snapshot rather than publishing values stamped with an older time.

The read-only phone capability probe explicitly shuts down its original
failed HELLO socket before releasing the cancellation handle and opening
the single fresh legacy STAT connection. This preserves the existing poll
deadline and cooldown; it never sends STAT on the abandoned negotiation
socket. The loopback regression also holds an extra cloned handle until
the fixture observes EOF, independently of cancellation-handle cleanup.

### J2/C2/F5: checked radar and camera presentation lifetime

The existing radar and camera surfaces now share the same checked
texture-presentation path. Generation and source freshness are checked
before and after upload, alpha and show; a change or an expired receipt
retires the cached texture and attempts hide/clear. Failed suppression is
retried before any new upload. The camera mailbox includes its exact
enable epoch; disabling/re-enabling, including within one control tick,
cannot reuse an earlier image. A failed presentation consumes that camera
frame, and recovery requires another frame rather than replaying bytes.
Camera timestamps here remain local pipe-read completion times, not sensor
capture times. Radar expiry uses its existing one-second receipt budget;
camera uses its existing 500 ms read-receipt budget. Unknown radar remains
the no-data/unknown display, not a safety assertion; separate current hand
evidence may fill a clearly labeled partial row as described below.
The existing HUD_VIS/FLOOR_VIS fields mean confirmed current visibility;
zero is not proof of physical suppression when the compositor reports an
error. Native backend calls are not atomic; the guards suppress and retire
on observed failures, not a guarantee of invisible compositor content.
The regression tests use mock backends and synthetic pixels only; no
OpenVR, D3D11 device, live camera, physical radar or safety validation.

### G4: independent partial HUD evidence

The Auto HUD now confirms low reported hand height and near obstacle distance
on separate four-packet histories. Loss of one channel revokes only that
channel (even if a newer datagram arrives in the same drain); cached frames
cannot rearm the alert. When the current VFRD packet has a tracked head and
distinct valid hand but no current grid, the HUD can show a fresh hand-only
row alongside **NO CURRENT RADAR DATA** and **UNKNOWN IS NOT SAFE**. It never
shows an inferred map, clear ring or obstacle distance from hand evidence;
the Auto floor surface stays hidden without radar. Current hand-only content
has the same guarded one-second receipt lifetime as full radar. Missing or
invalid height/tilt are placeholders, exact Boolean flags are required, and
out-of-grid markers are omitted, not clamped to a false position. These are
reported coordinates/availability, not proof of a physical safety boundary.

В автоматическом HUD близкое препятствие и низкое положение руки подтверждаются
независимыми сериями из четырёх принятых пакетов. Потеря данных сбрасывает только
соответствующий канал. При свежей корректной руке, но пустой карте, отображается
отдельное показание руки вместе с предупреждением об отсутствии радара; карта,
зелёное кольцо и расстояние до препятствия не выдумываются. Автоматический
оверлей пола без карты скрывается. По истечении секунды числовые показания
прекращаются, вне области маркеры не прижимаются к краю. Это данные датчика,
не физическая гарантия безопасности.

### R4: interactive stationary SDR text chart

The Android optics settings include an explicit local SDR reading chart
button. It uses the existing idle, focused calibration preview, with the
additional interactive/unlocked display gate. One generated 1080×1080
SDR bitmap is used independently in each clipped eye. Holding the chart
crops the immutable raster symmetrically to 720×720 (1.5×); release,
pointer cancellation, leaving the chart or ten-second timeout restores
1×. Closing, resize/focus loss, tracking start, a connected video peer,
screen lock or lifecycle retirement removes the chart. The clock fence
rejects rollback and timeout does not rearm the same held gesture.
It is a synthetic stationary comparison with fixed symmetric centers,
not the user's lens calibration, live render, head-motion compensation,
resolution increase, or measured readability. It does not start a
service, alter the stream, use camera/gyro/mic data or save any settings.
Host tests cover the interaction state and source wiring; actual phone
presentation and subjective readability remain untested.

### P6/T5/L6: stale evidence boundaries

The opt-in coupled-hands guard retires its measured pair on an empty or
failed skeleton acquisition, rejected SDK ordering, camera generation
change, or separation beyond the exit threshold. It does not infer a
replacement pair across a crossing. P6 remains disabled by default;
the acquisition replay tests do not establish physical tracking accuracy.

The offline T5 reading-lock preview requires an exact presentation-time
scope, sample sequence, freshness and current eligibility before correction
is exposed. It is not connected to a live display or headset.

The read-only VRChat FBT audit accepts only the recognized calibration
lifecycle message forms. Unrecognized suffixes are uncertainty, never
new attempt or completion authority. This is historical log evidence,
not verification of current physical tracker accuracy.

### F7: raw SDK timestamp comparison / Сопоставление меток SDK

The existing local depth diagnostics also show a rolling comparison of the last accepted selected-body raw skeleton SDK timestamp and the next usable depth frame received within 100 ms. Each accepted skeleton contributes at most one pair. This is passive metadata from the already-running sensor, no additional acquisitions. Contended selector/sample locks discard the diagnostic window rather than waiting on the capture thread. Counts of equal/earlier/later depth timestamps are not synchronized frames, timestamp units/latency, pixel-to-player identity or silhouette permission. The aggregate needs eight pairs across at least 500 ms in the last two seconds; route/body/tilt/seated changes, lost tracking, invalid/decreasing SDK stamps, failed acquisition or timeout retire the current window. Local STAT contains counts/age/span only, never raw IDs, timestamps, positions or pixels. The feature does not use or display a player mask or control input. The [Kinect SDK depth stream documentation](https://learn.microsoft.com/en-us/previous-versions/windows/kinect-1.8/hh855233%28v%3Dieb.10%29) and [sensor API](https://learn.microsoft.com/en-us/previous-versions/windows/kinect-1.8/hh855326%28v%3Dieb.10%29) describe the separate streams; this independent-stream comparison does not establish a player association.

В существующей диагностике глубины показывается сопоставление меток SDK последнего принятого сырого скелета выбранного тела и следующего пригодного кадра глубины, полученного менее чем через 100 мс. Каждый скелет учитывается не более одного раза, дополнительных захватов нет. При занятых блокировках наблюдение сбрасывается, а поток захвата не ждёт их ради этой диагностики. Равные, более ранние и более поздние метки не подтверждают синхронизацию, задержку или принадлежность пикселей человеку. Нужно не менее восьми пар за 500 мс в окне до двух секунд; смена датчика/тела/наклона/режима, потеря трекинга, ошибка или нарушение порядка сбрасывают окно. В локальном STAT только счётчики и возраст окна, без исходных меток, идентификаторов, координат или пикселей. Маска и управление не активируются.

### J2/L5/F7: resource retirement and current presentation

Native video cleanup checks the owned D3D device's explicit loss reason
before returning a keyed slot and before per-resource teardown. A known
removed, reset or hung device abandons that generation; a generic failure
or an ordinary timeout alone does not establish device loss. Cancelled
sessions remain cancelled. Synthetic cleanup replay is not a GPU reset test.

The Android tracking service attempts release on its own CPU wake lock even
when the ownership query fails; a failed query no longer skips subsequent
Wi-Fi, transport and audio cleanup. The optional Wi-Fi lock remains uncertain
until a local readback confirms it is not held. A later stop may retry the
same handle. This does not establish actual radio performance or OEM power
behavior.

The isolated F7 coarse-mask presenter rechecks the caller's live ownership,
receipt clock and backend generation before and after each presentation
step, including cached visibility. A mismatch retires the preview lease.
It is not a live silhouette acquisition or a physical visibility guarantee.

G1 gives a queued skeleton frame precedence over new depth/radar or RGB
work. The worker uses a non-consuming check of its manual-reset skeleton
event and samples the auxiliary gate again immediately before conversion.
An admitted conversion attempt is paced even if conversion fails; an
earlier probe or a skipped attempt does not advance the pacing interval.
Missing skeleton events may still provide depth-only diagnostics. Already
entered SDK calls are not interrupted, and under continuous skeleton
backlog radar/preview may become unavailable rather than remain falsely
fresh. Actual Kinect latency and coverage require device validation.

Depth and RGB frames also carry independent SDK timestamp and local
receipt-order fences for the lifetime of the selected sensor. A duplicate,
zero or regressing timestamp cannot renew coverage, radar or camera data.
Rejected frames are still released to the SDK; previous valid receipts age
normally. SDK timestamps are ordering witnesses, not measured capture times.

Control Center ADB connection evidence is bounded to 15 seconds from the
probe start; an overdue or backward-clock result is retired rather than
reused as authority for a serial or its WLAN address. A completed local
ADB reply still has to meet its request deadline and exact state framing.
Android release metadata likewise expires from the check start; a delayed
check or clock regression cannot enable an old installer. These are local
evidence limits, not guarantees that a remote device remains connected.

H4 offers a separate, off-by-default **Keep history on failure** option
inside PC history. Once enabled, only observations collected after that
consent can survive a confirmed error exit of the exact owned launcher.
The report contains the same redacted PC rows and optional typed error code;
the original 60-second row lifetimes are not extended. No new observations
are collected after the exit. A clean or unconfirmed exit, changed route,
new Start, phone selection, clock regression or opt-out clears the eligible
history. Copying is still an explicit click. No disk or network destination,
raw device identities, addresses, transport logs, audio or pixels are kept.

R2 adds an idle-only **Virtual grip preview** card on the Controller tab.
It shows hand-local translation (combined length at most 15 cm) and a
single right-handed rotation up to 30° in X/Z, Y/Z and X/Y projections.
The synthetic forward and up axes are drawn separately, so a roll is
visible without inventing motion. Left/right are explicit draft labels;
there is no automatic mirroring, saved profile, live input/pose adjustment
or throw-velocity prediction. Leaving the tab or losing idle eligibility
discards the draft. Actual grip/aim calibration remains a hardware gate.

H2 preparation: the phone connection row can show the **buffer** dimensions
from an actual selected MediaCodec output buffer, after successful Surface
submission. The read-only metadata query is paced to at most twice per
second; strict complete crop bounds, current accepted-peer/decoder lifetime,
original receipt age (<1.5 s) and format/flush invalidation apply. Missing,
partial or unavailable metadata is omitted rather than replaced by the
configured size. No pixel readback, scaling change, transport message or
H2 acceptance is produced. These dimensions do not prove physical display,
ordinal correlation, encoder readiness or the requested stream geometry.

H2 candidate control framing is a strictly bounded, canonical ASCII record
codec shared by C++ and Java (`H2V1 OFFER`, `CONFIGURED`, `VISIBLE`, and
`REVOKE`). The expected attempt/route-generation/epoch/geometry/rate scope
and nonzero per-connection correlation challenge are provided by the caller,
not constructed from the received record. The challenge is **not** peer
authentication. Only an independently verified negotiated channel may use
these records; never sniff or inject them into legacy Annex-B. `AU` and
one-use `CHECK` remain local events, not accepted peer messages. Visible
geometry requires exact complete output/crop fields and a positive admitted
ordinal. The codec alone issues no permission: the separate ACK state machine,
same-connection AU framing, trusted owner binding and real decoder output
correlation are still required before any scaled stream can be enabled.

H2 candidate data framing now has a dedicated `H2A1` record: four magic
bytes, a big-endian unsigned payload length (1 byte through 2 MiB),
a positive big-endian signed 64-bit consecutive ordinal starting at 1,
and exactly that many original Annex-B bytes. This is not a legacy stream
format. Both ends validate a structurally single AVC/HEVC picture, with
repeated parameter sets and IDR required on the first frame; there is no
wire IDR flag. This is structural validation, not full RBSP decoding or
proof of SDR color metadata. A malformed, truncated or failed record retires
the connection adapter instead of resynchronizing. The Android reader keeps
at most 32 exact positive input PTS-to-ordinal mappings, published only after
the complete-AU submission callback succeeds; a dropped output consumes its
mapping without a visible ACK. Duplicate/unknown release or exhausted ledger
retires it. No actual MediaCodec caller, authentication, session negotiation,
socket activation or downscale is added by this adapter. Both H2 framing
tests use the same fixture; the native test can also emit its two records
to a local test file for the Java reader to consume byte for byte.

R7 manual floor plane check is available on the Kinect tab while the
Control Center is focused and no streaming session is active or uncertain.
Enter independent X/Y/Z floor-contact measurements in millimetres in one
coordinate frame (+Y up), explicitly confirm each entry, and add at least
four distinct horizontal positions (up to 32). Calculate fits the centered
equal-weight plane `Y = slopeX * X + slopeZ * Z + offset`, using the native
reference's 150 mm minor-axis spread, 15° tilt, 25 mm RMS and 60 mm maximum
residual bounds. The plane is reported only when all checks pass; adding or
removing a retained point invalidates the result. Uncommitted entries are
not part of the calculation. Leaving the tab, losing
eligibility or closing the draft clears entries. This calculator does not
read Kinect, modify floor/profile/Chaperone, persist points or infer a safe
walking area. It checks consistency of manually entered measurements, not
their provenance or physical accuracy.

T4 manual sole offset calculator is a separate idle-only card on the same
tab. Enter independently measured foot-reference Y and physical-floor Y in
millimetres for each selected depth; the R7 fitted floor is not a substitute.
It requires at least two distinct depths in each of four bins over
1500–3200 mm, excludes ambiguous bin edges 1925/2350/2775 mm, accepts up to
32 manually confirmed samples, and rejects duplicate depths. The reference
four-knot envelope bounds offsets to ±40 mm and slope to 0.03, with constant
clamping outside the extreme knots. A residual RMS above 25 mm refuses the
candidate; the maximum residual is also reported. Neither an unaccepted fit,
fallback value nor the manually entered measurements alters tracking or
saved calibration; closing or losing eligibility discards the draft.

L1 manual limb hinge-axis check is available on the Kinect tab. Paste the
same explicit `VRFUSION_TWIST_AXIS_FIT_V1` input accepted by
[`fbt_twist_axis_cli`](../tools/diagnostics/fbt_twist_axis_cli.md), with one
limb and epoch, independent proximal directions, a sign hint and increasing
relative timestamps. Confirm independently observed inputs and calculate.
The exact model requires at least eight samples, observable cross products,
at least 30° sweep, non-ambiguous sign and at most 12° RMS wobble. A refusal
does not yield an axis. The result has only the numerical unit axis and
aggregate quality. The source text is consumed and the editor's undo state
cleared; no files are read, no data is saved or sent, no live pose is changed.

A5/D5 manual per-eye/per-channel estimator on the Optics tab accepts the
following bounded text with one normalized radius pair per row (6–256):

```text
VRFUSION_LENS_RADIAL_V1
SCOPE left red 1
POINT reference_r observed_r
```

The last line is a format placeholder, not a measured point. Scope selects
`left`/`right`, `red`/`green`/`blue`, and a positive maximum normalized
radius ≤2. All rows must use the same independently established center and
normalization; the calculator cannot determine physical center/scale. The
same input, terminated with LF or CRLF, can be passed explicitly to
`lens_calibration_preview_cli --independent-normalized-radii` (default OFF
and `--synthetic` remain unchanged). The numerical fitter enforces at least
four distinct radii spanning 25% of domain, condition ≤1e6, coefficients
within ±1.5, analytic derivative ≥0.05 across the entire domain, and maximum
residual ≤0.005. Refusal contains no coefficients. UI reports one selected
channel only; it does not apply or save optical distortion, change HDR,
infer another eye/channel, or verify physical lens accuracy. Both manual
text editors clear on consumption, loss of eligibility, or closure.

H2 now also has a dedicated Java TLS channel implementation exercised with
real mutual TLS on host loopback sockets. An externally verified selected
owner must provide the exact fresh scope, challenge, local identity and
both SHA-256 leaf certificate pins before opening its connected socket. A
fresh context and single-use attempt restrict TLS to 1.2/1.3 and ECDHE/AEAD
or TLS 1.3 AEAD suites; mutual certificate possession, role/usage, validity,
self-signed leaf and exact local/peer pins are checked, with no public trust
store fallback or identity supplied by an incoming record. On the encrypted
stream, PC sends one scoped OFFER, waits for CONFIGURED, and sends complete
H2A1 frames; phone sends scoped CONFIGURED/VISIBLE/REVOKE. Initial admission
is limited to eight frames, and phone VISIBLE needs its exact one-use
successful rendered PTS release. Record reads have a local two-second
deadline; malformed records, pin mismatch, repeated attempts and observed
owner retirement close the channel. The external coordinator must still
own and close the socket on route/handshake expiry and enforce the separate
ACK model's tighter lease. This host test exercises actual TLS; its decoder
callback is synthetic. No production listener, complete selected ADB pin-exchange,
native Schannel client, MediaCodec wiring, screen output proof or downscale
activation has been added. The default legacy stream remains unchanged.

The Windows-side in-process candidate is now a static Rustls/ring library
with an ephemeral rcgen P-256 identity. Its FFI accepts an already-owned byte
stream and exact selected public leaf/pin, transfers and closes only that
stream, delegates certificate/handshake validation to WebPKI/Rustls, and
does not use a system certificate store, private-key file, resumption, or
early data. Windows MSVC links with the matching static CRT. Host tests use
real Rustls-to-JSSE mutual TLS, including the C++ native H2V1/H2A1 framing
through the static ABI. The tested decoder is synthetic and the coordinator,
complete ADB public-pin exchange, production native consumer and MediaCodec remain
unwired. This does not enable video scaling. See
[`tools/h2_tls`](../tools/h2_tls/README.md) for the candidate build and its
external ownership/deadline contract.

Android settings now expose an explicit H2 public-certificate preview. The
operator enters the exact 64-character lowercase SHA-256 leaf fingerprint
from the selected PC and grants a single 30-second rendezvous. No saved
preference allows this automatically. Closing settings, editing the pin or
route, replacing the Activity, screen-off, focus loss and backgrounding
cancel the current gesture. The pairing provider operation is
`prepare_h2_v1` on `content://com.vrfusion.tracker.h2pairing` with that exact
public fingerprint as its argument and no extras. The incoming Binder UID
must be Android shell (2000), not root, system, or another app; the manifest
also restricts the provider with DUMP, and neither URI file access nor query
is implemented. The phone must be interactive and unlocked. A call cannot
arm itself or reuse a successful/failed in-flight claim. An app-owned
AndroidKeyStore P-256 signing key is not exportable; the generated
self-signed leaf must verify, and only its bounded public DER hex and
SHA-256 are returned. The exact ephemeral alias is retired at cancellation
or expiry; abandoned aliases in the dedicated namespace are swept on the
next explicit preparation after process death. The service does not start,
listen, or configure a decoder here. The pure ownership gate and SDK build
are checked offline; actual phone KeyStore, Binder and selected ADB
interoperability still require device verification before production enablement.

The PC selected-USB pairing example consumes a fresh in-memory Rustls
identity, permits only one fixed synthetic provider-call request, validates
the exact bounded public certificate reply and checks the independently
supplied selected owner generation before and after the call. It rejects
ambiguous selection and same-serial replacement; live ADB transport
ownership and the real Android Bundle serialization remain unverified.

The selected-ADB library module also implements the real bounded smartsocket and
shell-v2 wire exchange against an existing loopback daemon. It requires an
independent, still-current daemon/selection lease and exact USB serial,
USB path and transport ID; a transport ID alone is not a daemon generation.
It uses `host:devices-l`, exact `host:transport-id`, and a single fixed
public-certificate provider call, with strict bounded stdout, zero exit and
EOF. It now has a Windows process owner that verifies the exact expected
executable path, holds the selected daemon process handle/creation time,
and checks each fresh socket's exact reverse owner row before any command.
During reads through FIN it checks the held process and selected generation,
not a stale tuple. Twelve protocol tests and seven Windows owner tests use
synthetic loopback endpoints; the real selected-device controller and real
ADB remain unverified. No daemon is started or real device queried by the
fixture CLI.

The Android `H2SurfaceVideoSession` now provides a real MediaCodec adapter
and an alternate framed decoder-owner loop within the existing exclusive
`VideoSession.Gate`. It requires an externally authenticated connected
channel, exact scope and current Surface owner. CONFIGURED is sent only
after codec configure/start; complete AUs are submitted with unique
positive PTS. Before releasing an output, the pump rejects unknown PTS,
invalid or partial crop, mismatched dimensions, and non-SDR transfer
readback. Only an exact current successful Surface submission consumes
the corresponding TLS ledger entry and emits VISIBLE; drops consume
without an ACK. A bounded startup drain waits after the eighth AU rather
than reading an impossible ninth. Owner cancellation closes the exact
channel; the existing Gate waits for both workers and quarantines an
uncertain native release before permitting any replacement. Unit tests
cover actual pump/gate logic with synthetic media ports; SDK compilation
checks the real MediaCodec adapter. The route is now available only through
a second explicit local gesture after the public-certificate preview,
with tracking stopped. This transfers the exact ephemeral key and arms one
30-second test. A separate verified shell UID call `open_h2_v1` on the same
provider supplies the canonical public
`pcPin:challenge:attempt:revision:generationHex:epoch:codec:width:height:fpsMilli`
argument, checked against the locally selected PC pin. It binds an ephemeral
IPv4 loopback-only listener, then the Activity requests the existing Gate
to retire the legacy decoder and start the exact H2 Surface owner. After
one accept the listener is closed; an absolute deadline or owner revocation
closes the exact raw socket, including any blocked TLS handshake. The
returned `loopback_port` is public and must be reached only through the
independently selected ADB transport. A normal test retirement restores
the previous video request; opening settings, Stop, screen-off, Activity
or Surface change revokes it. No persistent opt-in. The host cross-engine
fixture now uses the real bounded endpoint, but actual Android KeyStore,
ADB forwarding and production native sender integration remain unverified.
No physical decoding or display latency has been verified. Default legacy
Annex-B is unchanged.

PC-side selected H2 now also has a complete direct-ADB TCP service and
mutual-TLS implementation tested against a synthetic loopback daemon. The
optional `VRFUSION_H2_SELECTED_ADB` native consumer candidate supports a
bounded parent-pipe preview protocol, a separately provided public pin and
the two explicit Android gestures. A successful CONFIGURED is required
before private scaling/encoder initialization; all subsequent sends use
H2A1 and the authenticated VISIBLE lease rather than legacy TCP. Delayed
already-in-flight output cannot renew the lease. A new source epoch or
lost selection/pipe closes the attempt without a legacy downgrade. The
candidate builds and CPU tests pass; the ordinary packaged consumer is
unchanged, the GUI/controller is not yet wired and actual hardware has not
been exercised. See `tools/h2_tls/README.md` for the precise boundary.

Native J2 teardown also rechecks the owned D3D device immediately before
each NVENC event removal, bitstream release and registered-resource removal.
Once device loss is observed, remaining per-resource calls are skipped and
the single encoder-destroy path remains. CPU replay covers removal during
each of four cleanup stages and distinguishes known loss reasons from an
unknown HRESULT. It does not claim a tested real GPU reset.

### Windows update download

The portable Control Center reports preparation, downloaded-byte percentage (capped at 99% until exact size), archive verification, and installer handoff. Cancel is available before handoff; closing during that phase requests cancellation and keeps the UI alive until its owned worker retires. Only the exact spawned curl or hash-probe child can be stopped; the actual installer/rollback transaction is never cancelled after the atomic handoff claim. Redirect bodies cannot count as archive progress; stage and SHA-256 verification remain unchanged. The shared process runner checks its original deadline before spawn, after polling/reading/observer callbacks and before successful return. A late successful exit cannot publish an expired result. Synthetic tests exercise cancellation-versus-handoff and owned child cleanup, not real download or installation.

### Android update download

Manual APK downloads show bounded transferred-byte percentage. At 100%, the label changes to checking; only a verified exact size/SHA-256 and current-process private provider receipt can offer the normal Android installer. Progress and completion belong to one download ticket, so delayed UI events cannot affect a later attempt. One 30-second metadata and one ten-minute download budget use Android elapsed-realtime (including device sleep) and include connection, redirects, reads and verification; per-call socket timeouts are capped by the remaining budget. An OS call that returns after the deadline cannot publish proof; no promise that an individual blocked system call is instantly interruptible. The phone must still be idle, the release current, and install permission valid. No automatic APK installation. Tests use synthetic HTTPS responses, not an external network or a device.

### Protected USB video preview (experimental)

In Control Center → Optics, with only one authorized USB device selected and
no ordinary session running, choose **Start protected test**. A READY native
producer must already exist; the preview does not start SteamVR or phone tracking.
The optional native build checks its capability without opening GPU resources.
Enter the displayed public fingerprint on the phone and permit one certificate
exchange. Confirm pairing on PC only after the phone gesture. When the phone
reports the public certificate prepared, explicitly allow one encrypted video
test there, then confirm on PC. The bounded H.264 SDR test uses 1440×720 at 60 FPS
and 30 Mbps for up to 25 seconds. TLS connected is not frame evidence: only
the authenticated Surface-submission receipt changes that status. Cancel in
either UI; leaving the Optics tab, losing PC window focus, changing the selected
USB route or uncommitted target draft, or closing the PC app also cancels. The
PC has one absolute 88-second deadline from Start, including preparation. At
expiry no new gesture or queued receipt can publish, and a new test must wait
for the old child to retire. Completed results are historical and cleared on
route/scope loss. No fallback to ordinary streaming, saved opt-in or physical
image-quality claim. Actual phone/SteamVR/GPU end-to-end operation remains
unverified.

### Experimental native SDR contrast session

Control Center → Optics → **Start with SDR contrast** uses a one-session 1–40%
strength choice. Select H.264/HEVC SDR, 1–60 FPS cap and 5–150 Mbps CBR first.
Ordinary Start VR remains off and no preference is saved. The same explicit
launcher mode requires a capable native binary, the 120-FPS native source,
and no frame-marker/camera/raw/HDR/H2 fallback. A separate exact output texture
is registered per slot with no readback or source modification.
The encoded scene AU receipt is formatted by the owned launcher and shown as
first scene frame sent in Control Center; it is not a phone display receipt.
Only isolated GPU parity was physically verified before this integration;
live NVENC p99, bitrate/quality impact and optical readability still need
hardware validation. No automatic effect or adaptive change.

### Native per-frame virtual projection geometry (A5/D5 precursor)

The producer now publishes an optional generation-specific metadata sidecar
with the same user ACL as the native texture ring. Existing VGS2 shared
state and texture names are unchanged. Under the same producer texture key,
metadata identifies the exact base sequence, scene epoch, capture QPC,
clamped applied stereo shift and the symmetric **virtual render-frustum**
centre from the same constants used by GetProjectionRaw. Standby frames
never carry scene geometry. This is not a measured physical lens centre.
The reader uses a read-only mapping and requires the actual current texture
key and exact matching receipt; absence or mismatch cannot authorize quality
weighting. Source publication does not enable QP maps or alter video.

### Experimental native central-quality H.264 session

Choose the separate Optics **Start with central quality** action, with an
H.264 SDR 1–60 FPS and 5–150 Mbps CBR profile. No saved opt-in, no simultaneous
SDR contrast/H2/downscale/HDR. Actual keyed slot VGM1 geometry gates the scene
QP DELTA map. The scene map uses a virtual projection centre (not physical lens
centre or gaze) and actual frame shift; standby is neutral. Old helpers or
drivers and uncertain geometry cannot start a silent unweighted stream.
First weighted scene AU sent is a launcher log, not phone display evidence.
Isolated NVENC DELTA synthetic A/B previously ran; this production integration
still needs coordinated live hardware testing.

### Native encoder source-age admission

Native GPU frames use the same host QPC clock for publication age checks before
encoding, after encoding and immediately before the first TCP/H2 transport
handoff. The 100 ms limit is compared in integer ticks. If an encoded AU expires
before any byte is sent, it is discarded and the next picture requests IDR;
partial TCP AUs still complete or fail under the existing whole-AU deadline.
`GPU_NATIVE_AGE_DROPS_V1` / `VRFUSION_STAGE_AGE_DROPS_V1` report two cumulative
scene-epoch counts (before encode / before send), with exact generation, epoch,
sequence and monotonic emission time and completion delimiter. Retired, black,
foreign, replayed and expired samples cannot become current evidence. The UI
and sanitized snapshot show those counts only for the current owned native path.
They do not measure transport loss, panel FPS or complete headset latency.

The native-path **NVENC outgoing video payload** metric counts only complete
encoded scene AUs accepted by the local send path, with the actual 0.9–2.5 s
host interval, completed AU count and payload bytes. Both the producer and the
launcher preserve exact generation/scene epoch, sequence and source timestamp
(`GPU_NATIVE_RATE_V1` / `VRFUSION_STAGE_RATE_V1`, `END_RATE`). Missing, black,
retired, oversized or delayed reports are not zero bitrate; they are unknown.
This excludes transport headers, retransmissions and partial failed AUs, and
is neither link capacity nor proof of phone receipt. No adaptation is applied.

**Исходящий видеопоток NVENC:** фактические байты полностью завершённых
локальной отправкой AU сцены за интервал 0,9–2,5 с. Только текущий нативный
тракт; без измерения скорости сети, заголовков, повторных передач, доставки
на телефон или FPS дисплея. При отсутствии свежего отчёта, чёрном кадре или
смене сеанса показатель неизвестен. Настройки автоматически не меняются.

The selected phone decoder also reports optional `DEC_INPUT_BYTES_V1` with
exact decoder generation and interval sequence from `DEC_ACTIVITY_V1`. Only
successful picture-bearing `MediaCodec.queueInputBuffer` lengths are counted;
complete-AU paths include the AU, direct NAL paths count picture NALs only.
Invalid, saturated, absent or mismatched extension means unknown, not zero.
Its 2–10 s interval is phone-local and is not synchronized to the PC rate.
It is not a network receive counter, loss percentage or display measurement.

**Вход декодера телефона:** размер успешно поставленных на вход MediaCodec AU
или NAL с изображением за отдельный локальный интервал телефона. Интервал не
синхронизирован с ПК, поэтому разница показателей не доказывает потери сети.

### Raw FFmpeg scene freshness

At the raw pipe handoff, the driver now samples the local clock after locking
and rejects a presented scene older than 100 ms (or with invalid timing) before
writing any bytes. Retired/native epochs cannot start a raw write. Camera-only
and standby black frames do not claim a SteamVR Present timestamp and retain
their previous behavior. Once a whole raw frame starts, it completes intact or
fails; an entered native write cannot be recalled. `PIPE_STALE_DROPS` is a
cumulative driver-run count of raw scene admission failures, visible only with
a fresh non-native driver report, even when no scene was recently handed off.
It is not a network loss or display FPS measurement.

### Decoder stale presentation drops

The existing selected-route `DEC_ACTIVITY_V1` window remains byte-compatible.
An optional `DEC_STALE_PTS_V1` field carries only its exact generation, sequence
and count of rejected old/duplicate presentation timestamps. The launcher
accepts only a unique matching field bounded by ready minus coalesced and
submitted outputs. Missing/malformed/foreign samples leave this count unknown,
not zero; no old sample resurrection or freshness extension. The diagnostics
panel shows the count separately and the sanitized current snapshot exports it
only when measured. This is a decoder drop count, not network loss or display FPS.

### Live rotation freshness (Android)

Live Android rotation callbacks have a strict 100 ms local sensor-event-to-send
budget, checked before quaternion commit and again before native UDP send.
The held/stale PC pose horizon and 2 s local source observation are separate.
Recenter flags count only successful local UDP sends; skipped/failed sends do
not consume the ten-packet burst, and old receipts cannot debit a new burst.
This changes no KVRI wire fields, and successful send is not remote delivery proof.
The Android sensor gate and packet serializer, and the receiving PC decoder,
reject angular-rate vectors above a generous 100 rad/s magnitude fault ceiling.
A newer invalid sensor event revokes its previous gyro proof; reordered events
cannot resurrect it. Finite implausible rates are zeroed while preserving valid
rotation, timing and recenter flags. Existing malformed nonfinite wire packets
are still rejected. The ceiling is an engineering guard, not a sensor calibration
or measured user's physical motion limit.

### Local playback queue observation (Android)
In the visible Settings playback section, choose **Sample playback queue**
while the current connection is already producing fresh accepted-write playback proof.
The two-second observation counts frames offered to the bounded Java queue,
whole packets dropped for overflow, aligned frames accepted by AudioTrack writes,
and minimum/maximum observed queue depth. The result expires after ten seconds,
and is revoked on mute, connection/track replacement, microphone request, loss
of playback proof, local PCM age expiry, or closing/leaving the panel. Clear sample discards it.
Playback packets have an 80 ms local receipt-to-write budget, checked after queue
removal and before each native write attempt. Expired packets/remainders are
discarded and the fade restarted; the existing sample is retired rather than
counting expiry as overflow. This does not measure TCP transit, queued native
audio, acoustic latency or device-clock drift.
Microphone PCM uses the same strict 80 ms local budget from the first
nonempty fill's read attempt (including a partial read and queue wait).
Expired partial fills and queued packets are discarded before a new read
or wire write; rejected packets do not consume microphone sequence numbers.
The age is not a hardware capture timestamp and does not change consent.
It does not start audio, store PCM, enable the microphone, change the stream,
or infer hardware underruns, acoustic latency or device-clock drift.

### F2 independent neck-offset model preview (Control Center)
In Optics, open **Manual neck offset check** and explicitly confirm independent
markers. Paste the same bounded input as `neck_offset_cli`:
`VRFUSION_NECK_FIT_V1`, followed by 8–256 rows of `epoch time_us eye_x eye_y eye_z torso_x torso_y torso_z qw qx qy qz`.
Positions are metres in one OpenVR world frame; the quaternion maps HMD local to
world (wxyz). A single positive epoch, increasing positive microseconds and final
newline are required. Independently measured eye/torso markers, a stationary torso,
and varied turns and nods are essential. Using the generated VRFusion eye pose is
circular. The numerical preview shows the candidate offset and residual/torso span,
not the inferred absolute pivot. It refuses insufficient excitation, motion,
residuals, out-of-range or ambiguous fits; candidates outside the current 0–15 cm
slider range are explicitly marked. No automatic apply, persistence, live capture,
or physical accuracy claim. Input is consumed on calculation and retired with the
Optics panel/focus/session boundary.

### F2 floor versus independent up reference (Control Center)
In Kinect, **Floor vs gravity check** accepts the same three-line format as
`floor_gravity_cli` (`VRFUSION_FLOOR_GRAVITY_V1`, `floor_normal x y z`, `imu_up x y z`).
The normal can be explicitly filled from the current accepted manual floor fit
`Y = ax + bz + c`, using its signed up-facing normal `(-a, 1, -b)`.
Supply an independently measured UP direction (opposite gravity down), already in
the exact same physical coordinate frame. Do not derive it from the floor under
check. If the linked plane changes or its filled normal line is edited, the linked
calculation is revoked or refused. Manually entered separate directions can also
be used. The result is a signed angle (inverted normals are not treated as aligned),
with advisory 3° warning and 8° critical thresholds. No automatic calibration,
physical safety claim, sensor sampling, storage, or output of raw vectors.

### A6/B4 compositor callback cadence (Control Center)
In Dashboard, with a current locally owned session and selected-phone binding,
choose **Sample local callbacks**. The driver reports a bounded recent window of
valid `IVRVirtualDisplay::Present` callback intervals (at least eight, at most
128, at most two seconds), and counts consecutive callback-ID comparisons that
repeat, jump, or reverse. Missing/zero frame IDs, truncated Present metadata,
clock regression, long pause, generation or phone epoch change, inactive driver,
or stale sample yield unknown rather than fabricated values. The one-shot receipt
expires after two seconds or owner/route/focus loss. Counts are not dropped-frame
counts, game FPS, rendered orientation, network or decoder health, measured
panel VSync or motion-to-photon latency; current OpenVR PresentInfo contains
backbuffer handle, VSync metadata and frame ID, not rendered pose. This diagnostic
uses no renderer/encoder settings or sensor/device activation and does not change
the frame delivery path.

### A6/C1 selected-phone control response time (Control Center)
In Dashboard, **Observe existing replies** watches the existing negotiated
`GET_STAT` TCP command on the exact selected active phone route; it does not
issue new queries or change transport. The local PC monotonic interval starts
just before the command write and ends after the complete reply, excluding
connection/HELLO setup but including phone command handling and all TCP/ADB
transport time. Only a recognized modern negotiated reply with valid extension
and core capability fields is eligible; legacy/UDP, retained/idle and failed
or paused polls are not timing evidence. The selected-route label distinguishes
direct TCP from TCP through ADB forwarding (not necessarily the video route).
Up to eight unique fresh responses in the last ten seconds are shown, duplicate
UI polls cannot add samples, a missing/stale response retires the displayed
history, and selection/session/focus loss clears the observation. No IP, install
ID or clock values are exported. This is measured control-command round trip,
not network-only RTT, one-way latency, clock offset, VSync phase or photon delay.

### C1 Android preferred frame timeline sample (API 33+)
In visible unlocked idle Settings, explicitly sample 60 platform-preferred
frame timelines. The Android framework's deadline and expected presentation
values are in the `System.nanoTime` domain; the callback's local clock gives
signed deadline headroom, with a separate elapsed-realtime deadline for sample
lifetime. See [Android FrameTimeline API](https://developer.android.com/reference/android/view/Choreographer.FrameTimeline).
The report shows minimum/median headroom, the count of callbacks at a non-positive
headroom, and median predicted deadline-to-presentation interval. This is a
software scheduling prediction, not actual missed frames, physical scanout,
media/one-way latency or proof of rendering. Android 24–32 report unsupported;
no changes to display mode, rendering, tracking or audio. A one-use callback
registration ticket prevents stale callbacks from rearming after cancel, and
results expire after ten seconds or visibility/idle-scope loss.

### A4/R1 optional measured-elbow output experiment (Control Center)
In Kinect, with an active selected sensor, raw SDK smoothing 0, and a visible
focused Control Center, explicitly choose **Try for 15 seconds**. The driver
accepts only a fresh local command tied to the selected opaque sensor route,
with a one-use nonce and short same-PC monotonic deadline. It does not persist
or renew the preview. Eligibility is checked again for each newly acquired
body frame: current ownership, monotonic SDK sample, stable tilt/coordinate
frame, raw SDK bypass, both measured elbows, no saved elbow profile/offset,
no active or pending FBT calibration or torso collision guard, standing mode.
On any loss or transition the preview is retired. Cancellation applies to the
exact start token only. It alters only final virtual elbow position output,
with provisional 5 Hz minimum cutoff and speed adaptation; the raw outlier
gate is still based on the last accepted raw position, inferred samples hold
and reset the adaptive baseline. After cancellation or loss, a measured
frame must reacquire the position before inferred input is accepted again;
accepted output velocity is bounded.
The ordinary path and all other trackers, HMD, controllers, calibration, radar
and sensor states are unchanged. The accepted UI response is a requested lease,
not confirmation of physical tracking quality or every individual filtered
frame. This is not a fixed-bone or foot-lock implementation and has no physical
Kinect/VRChat validation.

### E4 depth coverage stability (local Control Center)
The recent 3×3 coverage minimum–maximum is derived from the driver's actual
processed depth samples, not repeated UDP polls. The fixed 64-entry window is
at most two seconds, with at least eight distinct receipt times covering
750 ms. A 300 ms gap, invalid reading, selected-sensor retirement or tilt
request-generation change clears the window; a report requires newest
receipt younger than 300 ms and a stable software tilt generation. The local
STAT extension carries only aggregate percentages/count/span/age; no image,
identity or recording. The UI shows the age and expires the report within
one second, including local time elapsed since the conservative request bound.
The coverage range is useful when adjusting Kinect placement, not a sensor
FPS measurement, physical stability, skeletal accuracy or clear-space proof.
No new depth acquisitions or setting changes are requested.

### A5/P3 full-window optical reference (Android, idle only)
In Settings → Optics, the full-window reference uses the same requested
`StereoGeometry` as the existing schematic, with per-eye clipped grid,
reticle and vernier. An explicit local click starts a non-renewing 30-second
preview only when the Settings content area has the exact dimensions and
screen origin of the current video root, the live selected surface/holder
are present, and tracking/video/update/H2 are idle. Touch anywhere or Back
closes it; focus, size, requested settings, session or surface changes
retire it. It draws synthetic lines, never camera/stream pixels, changes no
settings and does not keep the display awake. This is a practical manual
alignment reference, not measured physical lens calibration or accuracy.

### J4/B2 actual FBT host submission flags (local Control Center)
Each RunFrame uses the already computed pose once for the eight activated FBT
roles, preserving the original host-call order. Only after each individual
`TrackedDevicePoseUpdated` returns does the driver record that pose's validity,
connection and Running_OK flags; valid calibration freeze and deliberate held
pose are marked separately from ordinary valid. Inactive roles are unsubmitted.
The local-only report contains no positions, IDs or new pose acquisition; one
completed batch must span less than 100 ms and be younger than 250 ms, with
provider-generation retirement. The UI shows the conservative request-bound age
(up to one second) and all eight flags. These are completed host calls, not a
claim of simultaneous sensor measurements, physical FBT accuracy or game receipt.

### G3/N2 portable anonymous optics recipes (Control Center)
After loading a recipe into the PC draft, **Undo recipe load** restores the
exact previous local draft (including original float precision) once, within
60 seconds and only while the same selected pair and draft remain current.
An edit, explicit Apply, reset, another profile action, focus/tab/route loss,
or expiry discards the undo. Undo never sends a headset/driver command or
writes a profile; it is not a rollback of settings already applied to hardware.
For the exact current selected pair in Optics, **Copy recipe** copies seven
bounded fixed-point geometry values only (IPD, neck, scale, vertical offset,
divider, shift, HUD scale). No installation ID, profile name, route, orientation
flags or actual hardware identity is included. **Paste recipe** starts an
explicit non-renewing 30-second editor, accepts only the versioned canonical
format, rejects overlong/noncanonical/partial input, consumes input at review
and compares all values. **Load into draft only** requires the same current
selection epoch, exact unchanged base and shared state; it preserves local
flip/roll and clears pending optics commands. It never writes a profile or
sends/apply commands. Focus, tab, session, update or owner loss retires the
editor and clears its undo history. Use the existing separate Apply or Save
action only if the recipe is appropriate for the actual phone/headset.

**Android:** the same anonymous recipe may be pasted explicitly in idle
Settings → Optics. Exact canonical bounds, 30-second nonrenewing owner-aware
review and unchanged local/window/surface state are required. The preview
compares only picture scale, vertical offset, divider and HUD scale; only
these four local preferences are changed on explicit Apply. PC IPD, neck
and source shift, orientation, render-scale link, transport and tracking
are not changed. The raw editor is cleared on review, cancellation, focus
or lifecycle loss, not automatically read from clipboard or saved.

The idle Android editor can explicitly copy its four local display values as
an anonymous VRFUSION-DISPLAY-1 recipe. This clipboard action never reads the
clipboard and does not change settings. The PC accepts both recipe types:
the phone recipe leaves PC IPD, neck and source shift unchanged and labels
them as not provided. Imported values still require separate draft loading
and the existing profile approval. Android accepts either recipe type with
the same idle, 30-second, explicit review/apply gate. No identity, route,
orientation, or calibration accuracy is implied.

After a successful explicit Android import, Undo last display import is
available for up to 60 seconds in the same focused idle settings window,
only if the four values and exact display/surface scope still match the
imported state. It restores the prior four values with their original float
precision and consumes its receipt before the write. A subsequent edit,
other import, remote display setting command, scope/focus loss or expiry
retires the receipt. No automatic restore, profile/network write or durable
rollback history; normal settings persistence semantics remain unchanged.

### T1/B7 local Android playback attenuation
Settings → Playback provides a 0–100% VRFusion-only AudioTrack gain control.
It never boosts above unity, changes Android system volume, starts playback,
or affects microphone capture. Local and remote mute latches still override
gain; zero percent is an effective mute generation (old app-queued PCM
cannot revive after zero/unzero; accepted native frames cannot be recalled).
Positive attenuation changes do not reset the queue epoch. The exact owner
playback thread applies attenuation on an empty queue but never raises a
muted track until a fresh packet, checks native setVolume results, and
retains the existing fresh CONTROL/mute/write fences and fade-in. It resets to unity on process restart.
No physical audio volume or audible ramp quality is claimed by JVM tests.

### B6 LAN selection freshness and overlapping local IPv4 networks
Discovery rows are selectable only for 30 seconds from the request (not
from delayed UI receipt), and expire when a session locks selection.
If the reply address is locally assigned, a local network/broadcast address,
or more than one eligible physical local IPv4 interface matches it, the row shows an ambiguity warning and
cannot be selected.
The explicit idle codec survey also refuses an ambiguous interface instead
of choosing a longest prefix arbitrarily. This does not identify a physical
phone, change routes, modify Firewall, or automatically clear a previously
saved target. A fresh unambiguous search is still not authentication.

The explicit **Start VR via LAN only** action (selected private LAN IP,
phone audio off) keeps normal Start unchanged. The PC worker requires a
unique physical on-link source matching OS UDP source selection without a
datagram, then passes that source to the launcher. The launcher checks
its local route again before any ADB operation, disables even ADB device
enumeration and never falls back to ADB, wake/unlock or phone-service start.
Start tracking manually on the selected phone. Code 114 means the local
route could not be verified; remote reachability and phone identity remain
unknown. This is a one-start option, not a persisted routing policy.

Dashboard → Devices → LAN selection also offers **Check PC address**.
It uses the same local-only route source check on one bounded background
worker, reports the PC IPv4 address for 30 seconds from the request and
allows explicit Copy PC IP while the exact selected idle target and focused
Dashboard remain current. Switching target, tab, focus or Start retires
the result; a late worker cannot publish for a replacement target. No
automatic clipboard access, phone packet, settings or ADB action; Start
still independently rechecks its source. On Android, manual Start and the
exported tracking Start require an explicit valid unicast IP or hostname,
with no implicit default PC. The form rejects blank/malformed addresses
before dispatch; the service rejects invalid requests before ownership or
sensor/audio changes. Hostnames (including IDN) and scoped IPv6 are resolved
only on the existing asynchronous resolver path; invalid/non-unicast
resolved addresses are rejected. No automatic DNS lookup from the editor,
and no claim of reachability from syntax validation.

The Android address editor retains its exact pre-session manual draft while
showing an active tracking destination. Ending that session restores the
draft once, including an empty field or unsubmitted edits; an externally
started/retargeted session cannot overwrite the saved manual address.
The editor remains disabled during active tracking or Stop retirement.
This is Activity-local display state only, not a new connection or route.

### T4/R7 contextual raw ankle/foot clearance (local Control Center)
While the already-active selected Kinect body has both ankles and feet tracked
by the raw SDK, the driver derives their signed heights above that same raw
frame's normalized SDK floor estimate, and leveled ankle depth. It uses no
mirrored roles, avatar height, recenter offset, smoothing, new acquisition or
settings write. A fixed rolling window requires 18 distinct frame receipts over
at least 750 ms, up to 2 s; source/body/tilt changes, invalid reading, 150 ms
gap, >8 cm raw joint motion or changing estimated plane restart the window.
Only aggregate count/span/age, ankle depths and four height mean/ranges are
reported locally; raw coordinates/IDs never leave the driver. UI expires recent
reports at the conservative request-bound age of one second. This is a practical
contextual reference when standing still, not independently measured floor,
sole contact, physical accuracy or an automatic offset/calibration.

### H5 manual local peripheral shade (Android)
Settings → Optics: select 0–35% for the currently confirmed ordinary H.264
SDR stream, then close Settings. Zero is off and the choice is never saved.
A local paired radial black-alpha overlay is clipped to the two actual
visible eye content rectangles, below HUD/status/controls, with transparent
central radius. It uses exact applied source shift, current selected
peer/route and bounded decoded-buffer SDR metadata; unknown color, camera
mode, changed geometry/peer, interruption, Stop or lifecycle loss retires
the choice. No codec, brightness, system, audio, tracking or network change,
no automatic response to motion or tracking loss. It reduces peripheral
visibility and is not a safety boundary or a proven comfort improvement.

### H4 Android local diagnostic copy
In Settings, **Copy JSON sample** is available for a completed current
local playback queue sample or an idle software VSync/frame-timeline sample.
The action rechecks the exact audio owner/lease or focused idle timeline
receipt and age on click, uses fixed typed numeric keys with explicit units,
and copies only that report (never the whole Settings text). No raw callbacks,
addresses, identifiers, paths, clocks, PCM, images, logs or automated
transmission. The clipboard is only written on explicit consent; it is
never read. The JSON is diagnostic evidence, not physical display latency,
audio underrun count, audible playback, or a calibration result.

### G5 local tracking-start status (Android)
The phone's bottom bar separates tracking startup from video reception.
An accepted start records local starting/resolving, actual local sensor
setup completion, or a bounded 10-second invalid address/resolution/setup
failure. When a retarget fails and the previous tracker is still running,
the label makes that distinction. An accepted resolver's exact service
instance and start ticket gate completion; delayed/cancelled or replaced
requests cannot overwrite the current label. Rejected starts do not replace
an active/pending owner. No retry, new network query, tracking or audio
control, host string, identifier, or stored history is added. Locally
running sensors do not prove reception by the PC or a displayed frame.

### H4/L3/H6 desktop preflight JSON copy
The separate local socket, firewall profile and USB topology cards offer
**Copy preflight JSON** only for their current completed 30-second
request-bound receipt and a focused enabled click. Each report is independent:
fixed VRFusion port-presence states; profile settings with known inactive
distinct from unknown; or aggregate camera-function counts, fixed PnP problem
categories and observed topology relation. No IP, PID, paths, rule or device
names, serials, USB aliases, token, raw logs or timestamps. Copy rechecks the
same displayed observation, never launches a new query, and does not change
firewall or device state. Unknown is not a negative result, the port report
is not a bind/conflict/reachability guarantee, and topology is not physical
bandwidth or selected phone identity. No automatic clipboard read or send.

### Manual Android report viewer / Ручной просмотр отчёта Android

Dashboard → Android report viewer: explicitly arm the paste target, then press Ctrl+V. The seven exact V1 Android local reports (occupancy, playback queue, frame timeline, VSync callbacks, power snapshot, resting gyroscope observation, magnetic magnitude observation) are parsed into bounded typed fields only. Unknown, extra, malformed, oversized or multiple records are rejected. No raw text editor, automatic clipboard read, history, file, network, settings or session action. The imported result is historical and unverified, never remote retirement proof or end-to-end latency. Clear, leave the Dashboard, or lose focus to discard. This is a local viewer, not a transfer mechanism between devices.

The magnetic magnitude observation can be copied once, strictly within ten seconds of the actual measured receipt, in the same eligible focused idle Settings scope. Only sample count, elapsed span, mean and spread of magnitude in nT, and lowest Android-reported accuracy are exported. No raw axes, heading, location, timestamps, calibration or interference verdict. A revoked, consumed or clock-regressing receipt cannot rearm from a UI refresh.

The power snapshot is copied explicitly from a recent local read (strictly under five seconds from the oldest sample), at most once per read. Only temperature, battery voltage and fixed plug/charge/thermal state are exported; no raw current, clock, charger wattage inference or identifiers. Losing scope clears the receipt. Shared synthetic JSONL golden fixtures are consumed by Java and Rust tests.

The gyroscope rest export is available only after an explicitly completed local
rest observation in the same scoped, idle and focused Settings window. It
accepts one deliberate copy within the existing ten-second receipt lifetime;
loss of scope, new measurement or expiry retires it. The fixed report contains
only pair count (32–512), overlapping span (1500–3000 ms), gyro mean norm/RMS
and accelerometer RMS as bounded aggregate integers; no axes, sensor timestamps,
raw samples, identifiers or calibration changes. The desktop displays the
historical aggregate only; a slow physical rotation may resemble residual gyro
output, so the report does not prove stillness, true bias or calibration.

The read-only frozen FBT comparison is additionally fenced by the current local
Kinect selector epoch, slot and exact frozen snapshot ID. Leaving the Kinect
tab, losing focus, an expired/changed selector route or freeze, or editing the
comparison draft retires the pending request/result; the same later tuple does
not resurrect it. Control Center sends the new local-only `GET_FBT_PREVIEW_V2`
with the exact selector epoch, slot, request nonce and frozen ID; the driver
checks the active route and immutable freeze under selector-then-FBT locks and
echoes the tuple. The older V1 command remains available to older tools but the
new viewer does not fall back to it. This is local scope evidence, not a
physical or cryptographic ownership proof; it never renews the freeze or
applies settings.


### Local Windows native CI preflight

Run from an x64 Visual Studio Developer Command Prompt or Developer PowerShell:

    python -B tools/diagnostics/native_preflight.py --group quick
    python -B tools/diagnostics/native_preflight.py --group all

The quick group checks the KVRI parser and downscale consumer session contracts.
The full group shares the Windows CI native and initial deterministic fixture
catalog: 51 CPU-only runs, two GPU-dependent fixtures link-only. It does not
launch SteamVR, connect physical devices or install anything. These are not
the entire CI workflow or a Linux/compiler parity claim. Outputs are isolated
under build/native-preflight-*; for a custom location use a new directory via
--output-dir. Tests run sequentially with /W4 /WX, bounded compile/run time,
and stop on the first failure. No workflow shell code is interpreted locally.

Native stale-frame totals remain cumulative per scene. The PC interface also
shows a recent pair of drop counts only between adjacent, fresh reports from
the same active scene, with the observed interval duration. A gap, first
report, retired scene, expired observation or clock fault cannot produce a
recent count. The sanitized snapshot includes only those counts and interval,
never a source identity or absolute time. These observations are local
advice, not proof of network loss or a request to change settings.

The Android local audio settings show count-only age discard events for the
currently connected audio session. Playback counts discarded packets or
unwritten remainders; microphone counts expired partial/full capture blocks
or queued blocks before wire write. Empty reads, queue overflow and ordinary
mute/revoke are not counted as age discards. Counts saturate, reset on a new
connection, are not sent in STAT or VRA1, and are not acoustic delay, packet
loss, microphone activity proof or a hardware underrun measurement.

The PC audio card can display expired stereo queue frames for the owned
bridge (send/render). The native count-only report is forwarded only from
the authenticated helper stdout under this launch's ephemeral correlation.
Unknown, inexact, missing, expired, malformed or retired reports are not
shown; no PCM, endpoint identities or source timestamps enter the UI.
These are PC application-queue discards, not a network loss or sound delay
measurement.

After the first successful Surface submission, Android rejects decoder
outputs with local input PTS age of 100 ms or more (or invalid/future
local clock). The legacy adapter rechecks the exact chosen PTS after
metadata work before Surface release; startup is exempt to preserve
the first visible acknowledgement. H2 coalesces already decoded ready
outputs to one newest candidate after startup, releases unrendered
known PTSs without a visible ACK and applies the same local age gate.
Compressed reference input is unchanged. This measures local decoder
residence only, not network transit or display latency.
