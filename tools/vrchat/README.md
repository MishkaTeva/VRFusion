# VRFusion: avatar-aware FBT / профиль аватара

VRFusion is an OpenVR device driver and does **not** have access to the current avatar skeleton in an ordinary VRChat session. These optional tools export only 16 normalized numbers from an explicitly selected avatar, not its name, owner, ID, game memory, assets or world position. They do not inject code into VRChat. You do not need a Unity project to continue using body-only calibration.

## Вариант 1: исходный аватар в Unity (Animator)

1. Откройте **свой** проект аватара в поддерживаемом VRChat Creator Companion Unity. Скопируйте `Editor/VRFusionAvatarExporter.cs` из этого каталога в `Assets/Editor/` своего проекта. Подождите компиляцию.
2. В сцене выберите корневой объект аватара с валидным Humanoid Animator. Поставьте его вертикально в Т-позу: обе руки горизонтально в стороны, обе ноги прямые. Скрипт не меняет позу и не переупаковывает модель.
3. В меню Unity выберите **Tools → VRFusion → Copy avatar FBT profile (T-pose)**. Код `VRFAV1:...` копируется в буфер и выводится в Unity Console. Сохраните этот код отдельно, если хотите повторно использовать его с тем же аватаром.

## Вариант 2: текущий выбранный аватар через официальный Worlds SDK

Подходит, если исходного проекта самого аватара нет, но вы можете создать **свой** тестовый мир. Свой аватар загружать заново не нужно.

1. Создайте свой приватный тестовый Worlds SDK проект через VRChat Creator Companion с UdonSharp. Скопируйте `World/VRFusionAvatarCapture.cs` в `Assets/`. Создайте интерактивный объект с Collider, добавьте скрипт как UdonSharpBehaviour. Не включайте синхронизацию этого объекта. При желании привяжите локальный `UI.Text` к полю `output`, чтобы код отобразился в мире.
2. Используйте официальный **Build & Test** для локальной проверки своей сцены (или самостоятельно загрузите приватный мир, если это нужно; VRFusion ничего не публикует). Выберите нужный аватар, встаньте в спокойную Т-позу и активируйте объект. На принятие позы даётся 4 секунды. Нужно стоять прямо, руки горизонтально, ноги прямые. Если скрипт видит отсутствие обязательной кости или невалидную позу, он не выдаёт профиль. Если кость совпала с нулевой координатой мира, отойдите от начала координат.
3. Когда появится строка `VRFAV1:...`, скопируйте только сам код. Если копирование из сцены неудобно, такой же маркер выводится функцией `Debug.Log` в локальный `output_log_*.txt` VRChat. Официальное руководство по [Udon debugging](https://creators.vrchat.com/worlds/udon/debugging-udon-projects/) описывает доступ к логам. Обычно они находятся в `%USERPROFILE%\AppData\LocalLow\VRChat\VRChat`. Не нужно передавать полный лог. При необходимости активируйте Udon Debug Logging в тестовом запуске по официальному руководству, затем отключите его, поскольку оно может ухудшить производительность.

Компонент обращается только к `Networking.LocalPlayer` после локального `Interact`; не читает и не синхронизирует данные других игроков. Текст содержит только нормализованные относительные координаты; без ID, имён или глобальных координат. **Не** требуется сторонних модов, чтения памяти процесса, сетевой передачи данных или обхода EAC.

## Импорт и калибровка

1. В VRFusion откройте «Kinect и пол → Автокалибровка FBT и точки трекеров» и вставьте точную строку `VRFAV1:...` в поле «Код профиля аватара». Драйвер проверяет версию, длину, диапазоны и порядок анатомических ролей. Пример синтетического теста (НЕ профиль вашего аватара): `VRFAV1:0,550,0,800,-100,30,100,30,-100,350,100,350,-300,820,300,820`.
2. Встаньте перед Kinect в Т-позу. Нажмите «Автокалибровка под аватар» и держите позу до результата (24 стабильных измерения, как минимум 700 мс, максимум 15 с). Все восемь сегментов должны быть измерены. Если среди них есть пропавшие или предсказанные суставы, старый профиль сохраняется.
3. Значения справа подтверждены драйвером. Невязка `Δ` для каждой точки и максимальная невязка показываются в процентах нормализованной высоты «самая низкая стопа/носок → кость головы». Это расстояние во фронтальной плоскости, не полный 3D промах. При ограничении профиль использует ближайшие допустимые точки, а отмеченные роли требуют ручной проверки. Если максимальный остаток >18% высоты, **никаких** изменений не применяется (прежний профиль оставлен). Ограниченные результаты явно помечены, не считаются точным совпадением. Обычная «Автокалибровка тела» и ручные установки всегда доступны.
4. Затем повторите штатную Calibrate FBT внутри VRChat. Трекинг физического тела и скейл аватара — разные вещи. У аватара могут быть непропорциональные ноги, руки и туловище, а выбор [VRChat Height/Arms](https://docs.vrchat.com/docs/ik-20-features-and-options) влияет на размер при калибровке. VRFusion не меняет эти настройки или внутренний IK. Не обязательно добиваться пересечения центров всех сфер с костями модели; [официальный FBT guide](https://docs.vrchat.com/docs/full-body-tracking) объясняет допустимые точки на теле.
5. При желании храните отдельный текстовый код для каждой модели. Указанные проценты сохраняются в SteamVR, прежние значения можно восстановить с помощью ручных ползунков; Reset возвращает исходные суставы. Код не публикуется и не отправляется за пределы ПК.

## Диагностика назначения ролей FBT (только локальный лог)

Если после штатной Calibrate FBT часть трекеров назначена не туда, запустите
из корня VRFusion с явно выбранным локальным логом:

```powershell
python tools/vrchat/audit_fbt_bindings.py --log "<ваш output_log_*.txt>" --explain
```

Скрипт читает только подходящие записи IK; он не открывает игровые процессы,
не изменяет настройки VRChat и не отправляет лог. Без `--explain` формат JSON
не меняется; с флагом добавляются `diagnostics.reason_codes` и
`diagnostics.next_steps`: например, отсутствующий BEGIN/APPLY, ожидание новой
калибровки, недопустимая форма строки, регресс timestamp, отсутствующие или
конфликтующие первичные роли. Исходные строки, пути и неизвестные имена
трекеров не включаются в результат.

- `pending` означает, что после предыдущего BEGIN уже было PREP. Строки
  APPLY/назначений до нового BEGIN не меняют отчёт предыдущей попытки;
  корректные timestamp этих строк всё ещё учитываются в хронологии.
- `historical_match` означает соответствие прежнему эмпирическому набору
  ролей именно начатой и записанной попытки, а не физическую проверку позы,
  текущего аватара, точности или официальную гарантию API VRChat.
- `unknown` требует проверки причин; если наблюдается более 32 различных
  пар роль/тип у одного трекера, вывод ограничен первыми 32 и соответствие
  не подтверждается (причина `binding_variant_limit`). Повтор уже записанной
  пары не расходует лимит. Новый корректный BEGIN сбрасывает контекст.

Даже с восемью правильными ролями `physical_tracking_verified=false` и
`profile_changed_by_audit=false`: нужны отдельная проверка физического тела и
осознанное решение о калибровке. Не применяйте параметры автоматически по
этому отчёту.

## Формат и математика

`VRFAV1:` + 16 десятичных целых чисел, пары `(x,y)` в промилле высоты головы относительно самой низкой стопы/носка. `x` отсчитывается от таза в сторону анатомической правой руки по горизонтальной линии плеч. Порядок: таз, грудь, левая стопа, правая стопа, левое колено (на 25% длины бедра выше), правое колено, левая верхняя рука (середина), правая верхняя рука. Стопа — середина от носка к голеностопу, если носок есть; грудь — от кости груди на 35% к центру плеч. Эти точки являются приближением допустимых мест трекеров, а не экспортом внутренних калибровочных сфер VRChat.

Драйвер переводит физические сегменты Kinect в аналогичную плоскость и решает одномерную задачу наименьших квадратов для каждой пары: ближайшая точка на отрезке `joint -> adjacent joint`, ограниченная 0–100%. Если проекция отрезка почти нулевая, прежний процент сохраняется и роль отмечается. За диапазон костей точки не выносятся, никакие игровые данные не читаются. Смысл профиля — подстроить расположение виртуальных трекеров, а не растянуть реальные конечности. Нормализация использует кость головы (не глаз), поэтому при сильно различающихся пропорциях головы или модели точность падает. Это оценка по фронтальной геометрии, а не точная 3D подгонка.

Official API references: [Unity Animator.GetBoneTransform](https://docs.unity3d.com/ScriptReference/Animator.GetBoneTransform.html), [VRChat Worlds SDK Player positions/GetBonePosition](https://creators.vrchat.com/worlds/udon/players/player-positions/), [Udon debug logging](https://creators.vrchat.com/worlds/udon/debugging-udon-projects/).

The exporter scripts are source examples for a supported Unity/VRChat SDK project; they require compilation and Build & Test in that project. No editor or world is installed, launched, uploaded or published by VRFusion.

### Desktop stop-frame

Ordinary T-pose capture holds eight FBT devices, and also records three optional
headset/controller poses if all three are continuously measured and stable.
After capture, take the headset off, check the desktop-only confirmation, and
click the full stop-frame button. Do not wear the headset while its displayed
orientation is held. The same saved sample now fixes HMD position/orientation
and virtual controller poses, without freezing buttons, radar, or underlying
real sensor tracking. Manual tracker percentages and XYZ still update. Release
all held poses before putting the headset back on. The transient hold expires
after five minutes unless explicitly renewed; no pose is saved to disk. If
headset or hand data were missing or unstable, ordinary FBT hold remains usable
but full stop-frame is unavailable until a new capture succeeds.
