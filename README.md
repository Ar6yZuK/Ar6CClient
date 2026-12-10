# Ar6CClient

Графический клиент Ar6CServer для Windows и Android. Показывает снимки
экрана, полученные от сервера, и позволяет отправлять и скачивать файлы.
Сервер в этот репозиторий не входит.

Для контроля версий используется Git. Команды ниже запускаются из корня
репозитория (`git rev-parse --show-toplevel`).

## Запуск

Установите Rust с поддержкой edition 2024, Cargo и `rustfmt`. На Windows
для toolchain MSVC нужны C++ Build Tools. При первой сборке Cargo может
понадобиться доступ к crates.io и GitHub.

После запуска укажите адрес своего Ar6CServer в **Settings** → **Apply**.
Если ввести только IP-адрес, клиент использует порт `5000`. Сервер должен
быть доступен с устройства, на котором запущен клиент.

**Windows**

```sh
cargo run --locked
```

**Android**

Нужны Android SDK/NDK, `adb`, `cargo-apk` и Rust-таргет устройства
(например, `rustup target add aarch64-linux-android`). Для release-сборки
задайте `CARGO_APK_RELEASE_KEYSTORE` и `CARGO_APK_RELEASE_KEYSTORE_PASSWORD`
в окружении запуска `cargo-apk`; не добавляйте ключ или пароль в Git.

```sh
adb devices
cargo apk run --lib --release -d DEVICE_SERIAL
```

Подставьте вместо `DEVICE_SERIAL` идентификатор из `adb devices`;
для беспроводной отладки сначала подключите устройство через `adb`.

## Проверки

```sh
cargo fmt --all -- --check
cargo test --locked
```

Модульные тесты не требуют сервера. Для ручной проверки подключитесь к
своему Ar6CServer: откройте просмотр снимков, запросите следующий снимок
нажатием на изображение и проверьте скачивание файла через диалог сохранения.
Проверки на Windows не заменяют запуск APK на устройстве.

Карта кода: [docs/architecture.md](docs/architecture.md).
