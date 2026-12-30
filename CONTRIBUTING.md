# Contributing to VRFusion / Участие в проекте

VRFusion is a DIY SteamVR system. Contributions that improve correctness, compatibility, accessibility, diagnostics and reliability are welcome. Read the [project README](README.md) for the architecture and current limitations before changing a component.

VRFusion — экспериментальная VR-система для SteamVR. Приветствуются исправления, улучшающие корректность, совместимость, доступность, диагностику и надёжность. Перед разработкой ознакомьтесь с [README](README.md).

## Report an issue / Сообщить о проблеме

Use the [issue tracker](https://github.com/MishkaTeva/VRFusion/issues). Describe the expected and actual behavior, revision or release, Windows/Android/SteamVR version, connection type, relevant hardware capabilities and reproducible steps. Include only sanitized logs; do not attach personal data, device identifiers, private IP addresses, credentials or raw sensor/audio/video recordings.

В [Issues](https://github.com/MishkaTeva/VRFusion/issues) укажите ожидаемое и фактическое поведение, версию компонентов, ОС, тип подключения, возможности оборудования и шаги воспроизведения. Прикладывайте только обезличенные журналы без идентификаторов устройств, личных данных, адресов, секретов и необработанных записей датчиков, звука или видео.

## Develop / Разработка

1. Work on a focused branch and keep changes scoped to the affected component. / Создайте отдельную тематическую ветку и меняйте только нужный компонент.
2. Follow the component's conventions: C++ for the OpenVR driver and native helpers; Rust for the Control Center and overlay; Java for the active Android app. Python is used by diagnostics and the legacy fallback UI. / Соблюдайте стиль соответствующего компонента.
3. Add a regression test for new behavior and failure paths. Prefer deterministic, offline tests before hardware tests. / Добавьте воспроизводимый тест, включая сценарии отказа; начните с локальных проверок без оборудования.
4. Review the diff before committing. Do not include generated binaries, temporary files, local runtime settings or diagnostic artifacts. Existing repository release assets are managed separately. / Перед коммитом проверьте diff: не добавляйте временные сборки, личные настройки и диагностику.
5. Open a pull request with a concise description, verified test results and any limitations. / В PR кратко опишите изменения, результаты тестов и ограничения.

## Local verification / Локальные проверки

See [build instructions](README.md#build--сборка), [tests](README.md#tests--проверки) and the [diagnostics guide](docs/diagnostics.md). Example commands from the repository root:

```powershell
.\build_driver.ps1 -NoInstall
.\build_apk.ps1 -SkipInstall -OutputPath .\build\VRFusion-local.apk
cargo test --locked --manifest-path .\vrfusion_ui\Cargo.toml
cargo test --locked --manifest-path .\vrfusion_overlay\Cargo.toml
python -B tests/test_stereo_contract.py
```

Use a new APK output filename. The driver build writes the checkout's driver DLL even with `-NoInstall`; avoid staging that generated change. Installation, SteamVR launch, phone deployment, physical sensor tests and GPU benchmarks are separate procedures. State whether a result is synthetic, hardware-assisted or from a real session; they are not interchangeable. Batch related tested changes before publishing to avoid unnecessary CI runs.

Для APK используйте новое имя файла. `-NoInstall` не устанавливает драйвер в SteamVR, но записывает DLL в рабочую папку; не включайте сгенерированный файл в коммит. Установка, запуск SteamVR, развёртывание APK и физические тесты выполняются отдельно. Указывайте тип проверки: синтетическая, аппаратная или реальная VR-сессия. Объединяйте связанные проверенные изменения, чтобы не запускать CI лишний раз.

## License / Лицензия

Contributions to VRFusion are licensed under the [MIT License](LICENSE); third-party components retain their own licenses. / Вклад в VRFusion распространяется по [лицензии MIT](LICENSE); сторонние компоненты сохраняют свои лицензии.
