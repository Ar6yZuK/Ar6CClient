# Карта Ar6CClient

| Задача | Файл и символ |
| --- | --- |
| Запуск на Windows | `src/main.rs` → `main` |
| Запуск, системные панели и доступ к файлам Android | `src/lib.rs` → `android_main`, `hide_navigation_bar`, `request_all_files_access`; `Cargo.toml` → `package.metadata.android` |
| Адрес сервера и сохранение настройки | `src/app.rs` → `MyApp::new`, `MyApp::show_settings`, `MyApp::save` (`eframe::App`), `parse_server_address` |
| Запрос снимка и декодирование | `src/app.rs` → `MyApp::request_screenshot`, `ScreenshotRequest`, `decode_screenshot` |
| Показ снимка, индикатор, повтор и выход | `src/app.rs` → `MyApp::show_screenshot_page`, `ScreenshoterView` |
| Выбор точки и удалённый левый клик | `src/app.rs` → `screenshot_pixel`, `MyApp::request_click`; `src/client.rs` → `Client::click_at_position` |
| Скачивание и сохранение файла | `src/app.rs` → `MyApp::receive_file_from_client_button`, `parse_file_offer`, `MyApp::update_file_dialog` |
| Отправка файлов и начальная папка диалогов | `src/app.rs` → `MyApp::ui` (`eframe::App`), `FileSenderView`, `FileDialogMyExt::with_default_path`; `src/client.rs` → `Client::invoke_operation_v2` |
| HTTP-контракт и типы запросов | `src/client.rs` → `Client`, `ClientInfo::api_version`, `types`, `Client::invoke_operation`, `Client::get_server_file`; `openapi_spec.json` |
| Тесты без сервера | `src/app.rs` → `tests` (адреса и декодирование снимков) |

## Потоки данных и правила

- Обе точки входа создают `MyApp`. Сеть и файловые операции запускаются
  через Tokio; диалоги и отрисовка обновляются в UI. Не удерживайте
  блокировки `Arc<Mutex<_>>` на сетевых `.await`.
- Снимки: запрос операции `4` запускается только при отсутствии ожидающего
  запроса. Задача декодирует ответ вне UI и отдаёт `ColorImage` через
  `oneshot`; размер ограничен пределом текстуры egui с сохранением пропорций.
  UI обновляет текстуру; до ответа может показывать предыдущий снимок
  с индикатором. Back или Esc (если настройки закрыты) сбрасывает просмотр
   и прерывает ожидающую задачу. Уже начатое `spawn_blocking` может завершиться
   после выхода, но UI больше не ждёт его результат.
- Нажатие на снимок ставит метку в пикселях исходного снимка с учётом
  размеров изображения в UI. Только **Click** отправляет операцию `5` с
  аргументом `Ar6CLibrary.MyPoint`. Во время запроса новые клики недоступны;
  успешный ответ обновляет снимок без сброса метки при том же разрешении,
  а ошибка не повторяет клик.
- Файлы: операция `6` возвращает SSE с UUID в JSON или пустым `data` при
  отмене. Только при наличии UUID клиент запрашивает `/getFile/{guid}`.
  Имя из `Content-Disposition` предлагается в диалоге, но путь выбирает
  пользователь. `File::create_new` запрещает
  перезаписывать файлы. На Android начальная папка диалога —
  `/sdcard/Download`; не переносите эту настройку на Windows.
- Адрес применяется и сохраняется только после валидации. Не допускайте
  логин, пароль, параметры запроса или фрагмент в базовом URL.
- `Client` формирует HTTP-запросы и передаёт `api-version`. При правках
  сохраняйте соответствие между спецификацией и клиентом, включая коды
  операций и форматы ответов. В каталоге V2 поля `parameter` и `return`
  допускают `null`.
