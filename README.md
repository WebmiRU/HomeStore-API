# HomeStore — Rust backend

Экспериментальная Rust-ветка. Рабочая Go-ветка `go-backend` не изменяется. Исходная реализация Go сохранена в `legacy/go/` как эталон контрактов, SQL, тестов и сборки; Laravel — в историческом коммите `591cf04ef98add424de5de6218d27267239c2093`. Не запускайте архивные Go-скрипты из корня.

```powershell
cargo test
cargo build --release
.\target\release\homestore-rust.exe
```

По умолчанию порт 8082, локальный интерфейс 127.0.0.1. Используется существующий config.json и SQLite, только чтение. При необходимости передать --config, --db, --owner, --port. ID владельца выбирается из single_user_mode/admin_user_id или явно через --owner. Не публиковать прототип в сеть.

Исходный Nuxt находится в frontend/. Общие ресурсы assets/, demo_data/, reference/, resources/ сохранены. Тестовая страница сканера встроена в EXE. Предыдущая инструкция прототипа сохранена в docs/PROTOTYPE.md.

Статус и ограничения: docs/STATUS.md.
