# HomeStore — Rust backend

Экспериментальная Rust-ветка. Рабочая Go-ветка `go-backend` не изменяется. Go-эталон сохранён в `legacy/go/`; Laravel — в историческом коммите `591cf04ef98add424de5de6218d27267239c2093`.

## Сборка и запуск (Windows / PowerShell)

```powershell
cargo test
cargo build --release
.\target\release\homestore-rust.exe
```

По умолчанию порт 8082, адрес 127.0.0.1. Используется существующий config.json и SQLite, только чтение. ID владельца выбирается из single_user_mode/admin_user_id или явно через --owner. Для отдельной копии базы: --db .\data\database.sqlite --owner ID. Не публикуйте прототип в сеть.

## Оригинальный интерфейс Nuxt

```powershell
cd frontend
npm ci
npm run generate
cd ..
.\target\release\homestore-rust.exe --frontend .\frontend\.output\public
```

http://127.0.0.1:8082/ — исходный Nuxt. /scanner — встроенная диагностическая страница (не требует Node). Без собранного Nuxt корень тоже показывает тестовый сканер. Опционально разместить статические файлы в data/frontend рядом с exe. Node нужен только для сборки фронтенда.

Данные, настройки и фото существующей Go-версии не изменяются. В Rust пока реализованы поиск, предметы, каталоги, чтение свойств, дерево хранилищ, чтение оригинальных локальных изображений. Полноценная авторизация, общие склады, операции записи, PostgreSQL, миниатюры и оставшиеся API — следующие этапы. Не используйте для полноценного складского учёта до завершения паритета.

Общие ресурсы assets/, demo_data/, reference/, resources/ сохранены. Старые Go-скрипты архивные. Статус: docs/STATUS.md.
