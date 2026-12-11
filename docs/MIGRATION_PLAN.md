# План переноса HomeStore на Go

Эталон: Laravel commit 591cf04ef98add424de5de6218d27267239c2093. Ветка go-backend. Фронтенд пока без изменений.

| Этап | Задачи | Состояние |
|---|---|---|
| 0. Основание | Список маршрутов, HTTP сервер, репозитории, первый read-only срез, дифференциальные тесты, CI | Первый срез CI прошёл |
| 1. Стабилизация | Исправить CI, зафиксировать go.sum, проверить сборки и реальное сравнение первых методов | В работе |
| 2. Схемы | Инвентаризировать PostgreSQL-типы, constraints, FK, enum, JSON, IP, decimal, soft delete; версионированные миграции SQLite и PostgreSQL; тесты чистой БД и обновления | Не начато |
| 3. Авторизация | Login/logout, bcrypt, токены, throttling, пользователи, права, журнал входов; тесты на двух БД | Частично: bearer, login/logout, аудит auth; новый CI не подтверждён |
| 4. Справочники | CRUD единиц, справочников и значений, групп свойств, свойств, категорий, поставщиков; валидация, уникальность, дерево, аудит, корзина | Частично: все 6 unit routes реализованы; тесты ещё не подтверждены |
| 5. Склад | Склады, вложенные хранилища, предметы, свойства, коды, права доступа, дерево содержимого, фильтры | Не начато |
| 6. Операции | Пополнение, списание, частичные количества, коррекции, отмена, одновременные операции, аудит, отчёты | Не начато |
| 7. Изображения | Локальные файлы/S3, безопасный SVG, миниатюры, логотипы, аватары, очистка, дедупликация | Не начато |
| 8. Этикетки | Пресеты, списки, PDF, кириллица, QR/штрихкоды, размеры и печать | Не начато |
| 9. Поиск | Обычный поиск и точные коды для обеих БД; сохранить расширенный PostgreSQL поиск; явно допустимые различия SQLite | Не начато |
| 10. Миграция данных | Импорт PostgreSQL и файлов, экспорт/импорт SQLite, резервные копии, восстановление, сверка данных | Не начато |
| 11. Дистрибутив | Статическая сборка Nuxt, go:embed, один EXE с SQLite, Windows/Linux, первый запуск, LAN, офлайн | Начальная сборочная инфраструктура; CI не подтверждён |
| 12. Приёмка | Полный API-паритет, проверки реального фронтенда, конкурентные операции, обе БД, чистые ОС, release gate | Не начато |

## Цикл работы по модулю

1. Изучить Laravel routes/controllers/requests/resources/models/services/observers/migrations и существующий фронтенд-контракт.
2. Зафиксировать сценарии, граничные условия и ожидаемые результаты на эталоне.
3. Реализовать общую бизнес-логику, адаптеры и миграции; избегать параллельных реализаций домена.
4. Добавить unit, integration и live differential tests; сверить изменения данных, аудит и права.
5. Запустить проверки, не скрывать skips или падения. Обновить routes.json только при реальной реализации.
6. Обновить STATUS, TEST_MATRIX, при необходимости ADR; зафиксировать в Git.

Ближайшая задача: проверить CI нового auth-среза и зафиксировать зависимости; затем CRUD пользователей и единиц с аудитом, правами и схемами. Остальные части переносить вертикальными срезами с тестами, не начинать массовую замену без проверяемого поведения.

## Критерий релиза

Все основные маршруты и сценарии покрыты успешными тестами на обеих БД. Складские инварианты, безопасность и совместимость фронтенда обязательны. Допустимые различия поиска описаны в ARCHITECTURE.md и проверены отдельно. Чистая установка и обновление, перенос/восстановление данных и сборка Windows без внешних runtime подтверждены. Текущий release gate проверяет только отметки маршрутов; его нужно дополнить доказательством покрытия и реально выполненными тестами до релиза.

Пользовательские настройки GET/PUT option добавлены после unit CRUD; проверка CI ожидается. Следующие справочники: property-group, dictionary, property; затем user/warehouse/store/item.

Группы свойств: 6 routes, CRUD, счётчик свойств, аудит и миграция v4. Следом dictionary и property. CI новой реализации не подтверждён.

Dictionary и вложенные values: 10 маршрутов, SQLite v5, атомарное создание, мягкое удаление, аудит, тесты. Следующий модуль property. Зависимости зафиксированы. CI нового среза не подтверждён.

Property CRUD: 6 routes, SQLite v6, связи и soft-deleted metadata. Следом user/warehouse/store/item, typed values при переносе item. CI нового среза не подтверждён.

User routes: 6 из 7, кроме avatar; локальный bootstrap пустой БД. ADR-006: управление чужими аккаунтами требует административной роли, пока запрещено. Далее категории/склады/хранилища и предметы. Новый CI не подтверждён.

Warehouse CRUD и access grants добавлены, SQLite v7. Дерево contents зависит от store/item; следующий этап — их перенос и каскад прав. Проверить CI и ADR-007.

Vendor CRUD перенесён, SQLite v8; операции с логотипами и очистка файлов отдельно. Category зависит от корректного счётчика доступных предметов и общей схемы store/item, поэтому переносится вместе с ними.

Category CRUD и база store/item добавлены, SQLite v9. Category properties будет реализован вместе с item properties. Далее полноценный store и item CRUD, коды, вложенность и складские операции.

Store CRUD added (6 routes). Next: item CRUD with typed values/codes and partial settings; then storage contents tree and exact code/search API. SQLite code label-list FK to be added with label schema.

Code UUID/orphan summary and deletion/conflicts implemented. Exact code search requires item/stock/label resource parity; orphan preview requires PDF. Item properties normalization and transactional replacement prepared, next initial stock and partial logic before item mutations.

Item read routes added, SQLite v11 (partial settings/remainders, image pivot). Next transaction journal, initial quantity, coded quantity, item mutations and stock operations. Expand live fixtures for full item resource parity.

Movement read API and journal schema v12, transaction recording helper added. Next integrate ordinary and coded item writes and partial settings with journal; implement reversals and operation batch as atomic transactions.

Item create/delete added with initial journal record. Next item PUT including norm decisions/custom and atomic operation/reversal. Intentional rejection of negative quantity and mutually incompatible modes rather than silently dropping a mode; document final acceptance.

Item PUT added; next apply stock operation batches and reversals under same lock, exact code lookup, contents, audit views. Partial/custom full endpoint parity requires broader fixtures and decision on multi-property representation.

POST /operation added, stock and audit transactional. Next reverse selected rows against current balance, restore released code only if still available, correction. Multi-property simultaneous changes can succeed when final common quantity fits; impossible balances still require schema decision.

Selective reverse added; next correction, stock exact lookup and contents. Incompatible code restoration returns error rather than creates phantom stock. Keep tracking parity gaps in STATUS.

Correction implemented; all three movement mutation routes now in code. Next exact code lookup, contents, search, labels/images and remaining reporting. Verify new CI, expand concurrency and mixed partial tests.

Contents API implemented; next code search incl. free labels and collision ordering, then search and image pipeline.

Exact code search and label schema v13 added; next full label preset/list CRUD and PDF, general search and images. Code label-list FK still deferred; do not silently drop old codes on migration.

Label preset CRUD and SQLite v14 seed catalog completed in code. Next list CRUD/blank labels, then actual PDF renderer; font metadata does not imply rendering support. Validate print geometry and full layout parity before release.

Non-PDF label-list routes implemented. Next label PDF pipeline (actual DataMatrix and Cyrillic font embedding), image upload/storage and search/report/trash. Code label-list integrity still requires migration/acceptance.

Purge route implemented (135/138): owner-only trashed records, atomic batch, no user purge, actual warehouse SET NULL semantics, preserve printed codes on label-list purge, block foreign-owned cascades and deletion of configured consumable property until explicitly detached. SQLite test covers cross-owner cascades, active/foreign records, warehouse/store/item survival and label code preservation. Full PG FK integration and new CI pending; latest 134-route CI 48194436784 / 48194436998 passed.

All 138 route signatures now have handlers, including three PDF routes. Pure Go DataMatrix vector generation, page/cell geometry, one-module quiet zone, adaptive Cyrillic TrueType text and embedded preserved font resources, scoped label-list/orphan selection, preview limit/count headers, audit. Standard Helvetica/Courier/Times map to Unicode DejaVu analogues; unsupported CID/Type1/symbol fonts and unrepresentable layouts/text return explicit errors rather than wrong output. New barcode/fpdf dependency checksums and CI are pending. PDF scanner/physical print comparison, real PostgreSQL schema, data import, S3 and release acceptance remain; 138 handlers is not 100% functional parity.

Pre-release repository layout moved to root, legacy non-runtime data organized. Remaining work: confirm CI after move, complete independently validated PostgreSQL schema/import, S3 adapter, full acceptance and offline UI smoke. No PHP source required in branch.

## PostgreSQL 19 update — 2026-12-11

Go-owned PostgreSQL v1 schema initialization, system catalogs and bootstrap are implemented and covered by the dedicated clean-database test (CI 48873972716). PostgreSQL 19.x is explicitly enforced; SQLite remains the default. Existing legacy databases are checked but never automatically rewritten. Exact legacy Hunspell requires server-side dictionary files; built-in Snowball is the fallback. Pending acceptance: full-schema backup/restore extended test (48874129230), real external S3, migration rehearsal on a copy of existing production data, broader endpoint parity and installer verification. No PHP runtime is required for a new Go-managed database.
