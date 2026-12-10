# Ar6CClient

Графический клиент Ar6CServer для Windows и Android. Показывает снимки
экрана, полученные от сервера, и позволяет скачать файл с сервера в
выбранное пользователем место. Сервер в этот репозиторий не входит.

Для контроля версий используется Git. Команды ниже запускаются из корня
репозитория (`git rev-parse --show-toplevel`).

## Запуск

Установите Rust с поддержкой edition 2024, Cargo и `rustfmt`. На Windows
для toolchain MSVC нужны C++ Build Tools. При первой сборке Cargo может
понадобиться доступ к crates.io и GitHub.

Укажите адрес своего Ar6CServer в `Client::new` внутри `MyApp::new`
(`src/app.rs`): сейчас адрес задан в коде. Для работы функций приложения
сервер должен быть доступен с устройства, на котором запущен клиент.

**Windows**

```sh
cargo run --locked
```

**Android**

Нужны Android SDK/NDK, `adb`, `cargo-apk` и Rust-таргет устройства
(например, `rustup target add aarch64-linux-android`). Для release-сборки
настройте подпись локально в секции `[package.metadata.android.signing.release]`
файла `Cargo.toml`; не добавляйте ключ или пароль в Git.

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
