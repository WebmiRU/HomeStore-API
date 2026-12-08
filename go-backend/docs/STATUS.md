# Состояние миграции

Обновлено: 2026-12-09. Ветка: go-backend. Laravel-эталон: 591cf04ef98add424de5de6218d27267239c2093.

## Реализовано в коде

- 138 API route/method пар зафиксированы в internal/api/routes.json, из них 135 защищённые.
- 9 из 138 маршрутов имеют обработчики вместо 501: health, login/logout и шесть методов unit (index/all/get/post/put/delete).
- Bearer middleware читает существующие токены, проверяет срок/отзыв, обновляет метаданные. Добавлены login/logout, проверка bcrypt, выдача SHA-512 токена, ограничение 10 запросов/минуту по IP, транзакционный аудит входа/выхода.
- Общий Repository и SQL-адаптеры pgx/modernc. Добавлена версионированная схема SQLite v1 для image/user/user_token/audit_log/unit и минимальная property. Полная схема ещё отсутствует.
- Unit/integration tests, manifest test, live differential test, начальный release gate и workflow CI добавлены.
- Отдельные документы правил, архитектуры, плана и матрицы тестов добавлены по требованию владельца.

## Проверки и известные проблемы

- Коммит b9cc831553c6914d5e8d34973b564b02100f1a20 — начальная реализация.
- Коммит 3232a99779e934e56c211e969cc35e4092777d9b — CI и изолированные fixtures.
- [CI run 48160808711](https://github.com/WebmiRU/HomeStore-API/actions/runs/48160808711) завершился ошибкой: internal/store/sqlstore/sqlstore.go:10:2: "time" imported and not used. Зависимости скачались, но сборка sqlstore и cmd/homestore не прошла. Последующие Windows/Linux build и live parity были пропущены.
- Импорт time удалён в 8a3b07b. [CI run 48161523663](https://github.com/WebmiRU/HomeStore-API/actions/runs/48161523663) завершился успешно: первый срез, оба драйвера, сборка Windows/Linux и live parity Laravel/Go. Это не свидетельство полного паритета.
- go.sum ещё не зафиксирован. Сгенерировать и закоммитить после успешного go mod tidy.
- Полные миграции, CRUD пользователей, общая авторизация/права, складские операции, поиск, файлы и frontend embed не готовы. Не использовать на рабочих данных.
- Release gate сейчас проверяет только полноту списка реализованных маршрутов; расширить его перед релизом.
- Сохранение полного основного функционала на SQLite — обязательное требование. Допускаются отличия только в расширенном текстовом поиске (см. ARCHITECTURE.md).

- Коммит 2d4dc7fce009ef2e200005250ea217483e27be98 — перенос login/logout и начальная SQLite миграция. Текущий коммит добавляет тесты auth, rollback SQLite и live parity Laravel ↔ Go/PostgreSQL ↔ Go/SQLite. CI 48162720586 завершился failure без jobs: повреждён YAML workflow из-за подстановки  Ограничения: rate limiter в памяти одного процесса; детали Laravel validation и заголовки throttling требуют дополнительных сравнений; avatar metadata есть, файловая выдача не перенесена. PostgreSQL использует существующую схему Laravel; полноценные PG-миграции Go ещё не готовы.

## Следующий конкретный шаг

Проверить CI нового среза auth, исправить расхождения и зафиксировать go.sum; далее CRUD пользователей/единиц с аудитом и проверкой прав, полные миграции для соответствующих таблиц. По мере работы обновлять этот файл, матрицу и план.

## Команды

Из go-backend: go mod tidy; go test ./... -v -count=1; go vet ./... . Для PostgreSQL тестов установить HOMESTORE_TEST_POSTGRES_DSN на изолированную БД. Live-сравнение: go test ./internal/api -run TestLiveParity -v -count=1 с переменными из README. Для проверки полноты релиза HOMESTORE_RELEASE_GATE=1 go test ./internal/api -run TestReleaseCoverage (ожидается ошибка до завершения переноса).
 в JS replacement. Текущий коммит восстанавливает сценарий. Подтверждения auth parity пока нет. Ограничения: rate limiter в памяти одного процесса; детали Laravel validation и заголовки throttling требуют дополнительных сравнений; avatar metadata есть, файловая выдача не перенесена. PostgreSQL использует существующую схему Laravel; полноценные PG-миграции Go ещё не готовы.

## Следующий конкретный шаг

Проверить CI нового среза auth, исправить расхождения и зафиксировать go.sum; далее CRUD пользователей/единиц с аудитом и проверкой прав, полные миграции для соответствующих таблиц. По мере работы обновлять этот файл, матрицу и план.

## Команды

Из go-backend: go mod tidy; go test ./... -v -count=1; go vet ./... . Для PostgreSQL тестов установить HOMESTORE_TEST_POSTGRES_DSN на изолированную БД. Live-сравнение: go test ./internal/api -run TestLiveParity -v -count=1 с переменными из README. Для проверки полноты релиза HOMESTORE_RELEASE_GATE=1 go test ./internal/api -run TestReleaseCoverage (ожидается ошибка до завершения переноса).

## Сборка одного бинарника (эксперимент)

Добавлены internal/webui (go:embed all:dist, SPA fallback, /api proxy, сохранение /image и /files), тесты маршрутизации, scripts/build-portable.py (закреплённая ревизия WWW d700cac2ee9dcfbc1c130277a75a5eebdcfdd4bc, npm ci/generate, временные каталоги, CGO_ENABLED=0), workflow go-portable.yml. Node нужен только при сборке, SQLite и статический интерфейс входят в EXE/ELF. Реальный build CI ещё не подтверждён; проверка офлайн-ресурсов, стартовый мастер, полноценный API, выдача файлов и миграции остаются задачами. Не публиковать как готовый продукт. Локальный тест PHP password_verify подтвердил fixture-password для тестового bcrypt-хеша.

Добавлен модуль unit CRUD с owner scope, soft delete, unique, счётчиками свойств, audit в одной транзакции. SQLite schema v2 добавляет audit_log.unit_id. Тест жизненного цикла SQLite и HTTP-сравнение detail/create/update/delete добавлены. Большие окна пагинации, полный текст ошибок и PG CRUD/аудит ещё требуют подтверждения. CI прошлого auth-среза был повреждён; новый прогон не проверен. Дистрибутив по-прежнему экспериментальный.
