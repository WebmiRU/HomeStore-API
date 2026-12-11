# HomeStore — Rust backend

Экспериментальная Rust-ветка. Рабочая Go-ветка `go-backend` не изменяется. Go-эталон сохранён в `legacy/go/`; Laravel — в историческом коммите `591cf04ef98add424de5de6218d27267239c2093`.

## Сборка и запуск (Windows / PowerShell)

```powershell
cargo test
cargo build --release
.\target\release\homestore-rust.exe
```

По умолчанию порт 8082, адрес 127.0.0.1. Используется существующий config.json и SQLite. База всегда открывается на чтение и запись. Старый `--write` принят для совместимости. ID владельца выбирается из single_user_mode/admin_user_id или явно через --owner. Для отдельной копии базы: --db .\data\database.sqlite --owner ID. Не публикуйте прототип в сеть.

## Оригинальный интерфейс Nuxt

```powershell
cd frontend
npm ci
npm run generate
cd ..
.\target\release\homestore-rust.exe --frontend .\frontend\.output\public
```

http://127.0.0.1:8082/ — исходный Nuxt. /scanner — встроенная диагностическая страница (не требует Node). Без собранного Nuxt корень тоже показывает тестовый сканер. Опционально разместить статические файлы в data/frontend рядом с exe. Node нужен только для сборки фронтенда.

Rust использует существующую SQLite-базу на чтение и запись; перед обновлением рекомендуется резервная копия. Реализованы карточки и каталоги, поиск, изображения/миниатюры, этикетки PDF, складские операции и частичные остатки, возвраты, корректировки, журнал и локальный backup/restore. Полный паритет ещё проверяется. PostgreSQL 19 и S3 подключены; расширенные права общих складов ещё в плане. Ubuntu Condensed поставляется как локальный ресурс фронтенда, без внешнего Google Fonts.

Общие ресурсы assets/, demo_data/, reference/, resources/ сохранены. Старые Go-скрипты архивные. Статус: docs/STATUS.md.

## Сравнение скорости

Запустить обе release-версии на одинаковых данных и известном штрихкоде:

```powershell
python .\scripts\benchmark.py --code 0123456789012 --requests 500
python .\scripts\benchmark.py --code 0123456789012 --requests 500 --workers 8
```

Заменить пример на реальный код. Скрипт проверяет совпадение основных данных предмета, прогревает серверы и измеряет среднее, p50, p95, максимум и запросы/сек. Для Go с авторизацией токен можно передать через `HOMESTORE_GO_TOKEN`. Сравнение не доказывает полную эквивалентность бэкендов; в Rust ещё нет всех обработчиков и логики доступа.

## Режимы работы

Обычный запуск: `cargo run --release` (чтение и запись).
При single_user_mode=false и без --owner требуется Bearer-токен. Сервер слушает только 127.0.0.1. Поддержаны CRUD карточек, справочников и хранилищ, пополнение/списание, журнал, возвраты и корректировки. Общие склады, полноценные права и функциональный паритет ещё в разработке. Перед экспериментами рекомендуется сохранять резервные копии.

## Тесты

`cargo test` запускает тесты из `src/tests/`. Они используют изолированную SQLite в памяти, не рабочую базу. Тестовые модули подключаются только при `cfg(test)`.

## Первый запуск SQLite

При отсутствии config.json создаётся локальная однопользовательская конфигурация и data/database.sqlite, если база отсутствует. Миграции SQLite 1–17 выполняются автоматически; применённые миграции не повторяются. Неизвестная импортированная схема не изменяется. PostgreSQL 19.x можно выбрать в настройках базы данных; после перезапуска работает нативный PostgreSQL API. SQLite остаётся вариантом по умолчанию.

## Настройки сервера Rust

Порт по умолчанию 8082. Старый Go config.json с 8081 не меняет этот default, пока порт не сохранён явно в настройках Rust (маркер config.rust-listen); `--port` переопределяет конфигурацию. SQLite и локальное хранилище можно менять с перезапуском. Сервер по-прежнему слушает только 127.0.0.1. Для перехода к авторизации сначала задайте пароль в профиле администратора.

## Переносимый дистрибутив

`python scripts/build-portable.py` собирает Rust release, статический Nuxt и внешние PDF-шрифты в `build/rust/windows` или `build/rust/linux`. Пересборка обновляет только EXE, data/frontend и data/fonts. База, конфигурация, изображения и архивы не включаются в дистрибутив и не удаляются. `--skip-build --skip-frontend` использует готовые файлы. `--frontend-only` обновляет локальные ресурсы. Для запуска переносимой сборки не нужны Rust, Node и Docker; конфигурация создаётся рядом с EXE даже при другом рабочем каталоге.

## Windows desktop

`cargo build --release --features desktop` — нативный трей и оригинальные иконки из последней Go-версии; portable-скрипт включает feature автоматически. Обычная сборка `cargo build --release` остаётся консольной, в Windows также получает иконку EXE. `--background` запускает desktop без браузера, `--console` оставляет терминал, `--quit` штатно завершает установленный экземпляр по пути config.json (совместимые `-background`, `-quit`). Двойной щелчок по значку открывает браузер. Контекстное меню: открыть приложение, показать/скрыть консоль, открыть папку программы, завершить работу. Оконная консоль показывает цветной диагностический журнал (INFO/WARN/ERROR), накопленный с запуска; крестик и сворачивание скрывают её, не останавливая сервер. Буфер ограничен 128 КиБ и 2000 строками. `--console` запускает отдельный терминальный режим без трея; вывод в перенаправленные потоки остаётся без ANSI-цветов.

## Установщик Rust для Windows

`python scripts/build-installer.py` использует прежний NSIS-сценарий Go (`legacy/go/installer/windows/HomeStore.nsi`), оригинальные иконки и Rust desktop release. Результат `build/rust/windows/HomeStore-Setup.exe` и SHA-256. Требования только на машине сборки: Python 3.11+, Rust, Node.js, NSIS 3.x. Установщик по умолчанию создаёт ярлык и HKCU автозагрузку; настройки, база, изображения, бэкапы сохраняются при обновлении и удалении. Сборка без Authenticode-подписи. В CI установщик публикуется отдельным артефактом после smoke-теста.

Если rustc аварийно завершается с Windows STATUS_ACCESS_VIOLATION, скрипт повторяет release-сборку с opt-level=2, затем 1. Можно собрать приложение в RustRover (`build --release --features desktop`) и упаковать готовый EXE без повторной компиляции: `python scripts/build-installer.py --skip-build`. Для нестандартного каталога передайте `--binary PATH` и, при необходимости, `--icon PATH` к сгенерированному `HomeStore-installer.ico`. Параметр `--skip-frontend` дополнительно использует уже собранный Nuxt. В режиме `--skip-build` убедитесь, что EXE актуален и собран с feature desktop.

### External application resources

The Rust executable contains code, database migrations and native Windows icon metadata, not frontend HTML or font data. The compiled Nuxt frontend (including the standalone `scanner.html`) is packaged in `data/frontend/`, PDF fonts in `data/fonts/`. A source checkout may use `frontend/public/scanner.html` before Nuxt is built. Missing scanner assets return an explicit 404, rather than silently embedding another UI. Portable and installer builds keep these resources outside the executable and preserve user data.

## PostgreSQL 19

Создайте отдельную пустую базу PostgreSQL 19.x и укажите профиль в настройках. Для переноса существующих данных SQLite сначала сохраните профиль и выполните «Копировать в пустую PostgreSQL». Затем выберите PostgreSQL, сохраните настройки и перезапустите. Для новой базы копирование необязательно; пустая схема и локальный пользователь ID 1 создаются при запуске. Для password-login требуется заранее перенесённый пользователь с действительным bcrypt-хешем. Смена движка сама по себе не копирует и не удаляет данные. Резервные копии активной PostgreSQL используют общий ZIP JSON, с опциональными оригиналами local/S3 и конфигурацией. Восстановление требует явного подтверждения, заменяет данные текущей базы и отзывает токены. Общие склады пока не поддерживаются в PostgreSQL. Сохраняйте исходную SQLite и резервные копии до завершения приёмки. CI выполняет отдельный production smoke на PostgreSQL 19.
