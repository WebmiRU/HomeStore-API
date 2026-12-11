# Состояние миграции

Обновлено: 2026-12-09. Ветка go-backend. Laravel-эталон: 591cf04ef98add424de5de6218d27267239c2093.

## Реализовано в коде (не равно проверенному паритету)

- 138 API route/method пар, 135 защищённых. 105 обработчиков вместо 501: health, login/logout, unit, option, property-group, dictionary/values, property, user (без avatar), warehouse, access, vendor (без logo), category.
- Bearer middleware, bcrypt, выдача/отзыв токена, ограничение 10 запросов в минуту, транзакционный аудит auth.
- Единицы измерения: CRUD, owner scope, soft delete, уникальность активных названий, счётчик свойств, аудит.
- Настройки: дефолты, частичное обновление, нормализация списка меню, изоляция владельцев, аудит изменившихся ключей.
- Общие репозитории и два SQL-драйвера. SQLite миграции v1-v14 покрывают auth, справочники, пользователей, склады, доступ, поставщиков, категории, базовые таблицы store/item и аудит. Полная схема ещё не готова. PostgreSQL использует Laravel-схему.
- go:embed SPA, раздельные маршруты /api и /image, экспериментальная сборка Windows/Linux без CGO с Nuxt frontend; npm только при сборке.

## Проверки и известные проблемы

- CI 48161523663: успешно проверен первоначальный срез (2 маршрута, оба драйвера, Laravel/Go live, Windows/Linux build).
- CI 48162720586: failure, повреждён YAML, jobs не стартовали; f7c8911 восстановил структуру.
- 874fd77 добавил CRUD unit; CI 48163859648 завершился ошибкой только на заключительной SQL-проверке (неверный dollar quote); поправлено 596b200. Устранены ошибочные dollar-quoted SQL-строки в workflow.
- 596b200 добавил option и SQLite v3. Текущий коммит добавляет property-group CRUD, SQLite v4, тесты жизненного цикла и live сравнение. CI 48164309513 (auth/unit/option) завершился успешно. CI 48164707501 (groups) завершился успешно. CI 48163453762 и 48163453545 успешно подтвердили экспериментальную сборку Windows/Linux и auth parity на обеих БД.
- Тесты: манифест, анонимный доступ, auth, rollback SQLite, unit lifecycle, option defaults/merge/owner/audit, SPA routing. Live сравнение Laravel/PG против Go/PG и Go/SQLite использует ограниченные fixtures.
- Оставшиеся проверки: точный текст ошибок (включая EN), большие окна пагинации, состояния и payload аудит на всех БД, офлайн frontend smoke test. Паритет не подтверждён для нового кода.
- Login rate limiter пока в памяти одного процесса. Файловая выдача не перенесена. Полноценные PG-миграции Go, импорт существующих данных, создание первого пользователя и права доступа остаются.
- Не использовать экспериментальную версию на рабочих данных. Release gate ещё не пропускает сборку релиза: 33 маршрута не перенесены.

## Следующие задачи

Проверить фактический CI нового кода, исправить расхождения ; go.mod/go.sum зафиксированы из успешного CI 48164309513. Перенести property-group/dictionary/property, user CRUD, категории, склады и далее по MIGRATION_PLAN. Продолжать вертикальными срезами с тестами. Полный основной функционал SQLite обязателен, допустимы только отличия расширенного текстового поиска. Обновлять STATUS, TEST_MATRIX и план в каждом этапе.

## Команды

Из go-backend: go mod tidy; go test ./... -v -count=1; go vet ./... . Для PostgreSQL тестов установить HOMESTORE_TEST_POSTGRES_DSN на изолированную БД. Live-сравнение: go test ./internal/api -run TestLiveParity -v -count=1 с переменными из README. Release gate: HOMESTORE_RELEASE_GATE=1 go test ./internal/api -run TestReleaseCoverage (ожидается ошибка).
Сборка: из корня репозитория python scripts/build-portable.py --os windows или --os linux; экспериментальная, не релиз.

Добавлены dictionary CRUD и вложенные values, атомарное создание, каскадное мягкое удаление с аудитом, ограничения владения родителем, SQLite v5. Тесты SQLite и live lifecycle добавлены; новый CI не подтверждён. Точный текст ошибок Laravel и полный JSON parity отдельных операций ещё требуют дополнительных сценариев.

Добавлен property CRUD, связи с удалёнными group/unit/dictionary, валидация владения, типы и русские/английские подписи; SQLite v6 добавляет поля property и начальную схему item_property (полноценная схема item и typed values — следующий этап). Тесты SQLite и live lifecycle; результаты CI ещё не подтверждены. Существующее поведение usesUnit() сохранено (смена на dictionary сбрасывает unit; смена на другие типы может сохранить ранее привязанную единицу, как в Laravel). Нужны более полные проверки ошибок и typed values при переносе item. Не использовать неполную SQLite схему на рабочих данных.

ccbac93: CI 48165217108 успешно проверил dictionary и зависимости. Добавлены шесть user routes (без avatar upload), bootstrap пустой SQLite, bcrypt и аудит без паролей, проверка собственного аккаунта. Изменение/удаление чужого аккаунта намеренно запрещены до проектирования admin-role (ADR-006). CI нового кода не подтверждён; первая SQLite схема неполная. Отдельная эталонная Laravel база для второй live suite исключает повторное использование изменённого состояния.

CI 48165696497 успешно подтвердил property CRUD и предыдущие модули. В bootstrap CLI исправлены экранирование LF/CRLF в литералах Go; новый CI ещё не подтверждён.

Добавлены warehouse CRUD (6 routes, без contents), access CRUD/list/forWarehouse (5 routes), права владельцев и shared grants, image pivot metadata/attach, SQLite v7. Проверки SQLite и live warehouse/grant lifecycle добавлены; CI не подтверждён. Передача владельца через чужой edit запрещена намеренно (ADR-007). Выдача файлов, дерево contents, store/item и полная каскадная авторизация остаются.

Поставщики: 6 CRUD-маршрутов, описание nullable, уникальность на владельца, чтение метаданных логотипа, мягкое удаление и аудит. SQLite v8. Загрузка/удаление логотипа и безопасная очистка общих файлов остаются в модуле изображений; CI нового среза ещё не подтверждён.

Категории: 6 CRUD-маршрутов, дерево, уникальность среди соседей, запрет циклов, изображения и атомарный аудит, каскадный soft delete. SQLite v9 создаёт базовые store/item таблицы (API пока не перенесён), счётчик items_count использует реальные данные и каскад видимости. Category properties, item/store API, типизация значений, коды и операции остаются. CI 48167124501 подтвердил предыдущий warehouse/access срез, новый CI пока не подтверждён.

CI 48167799314: vendor и все предыдущие тесты успешно. CI категории 48168289548 пока не подтверждён. Portable workflow теперь строит артефакты после каждого изменения go-backend и запускает native smoke на Windows/Linux с отдельным SQLite и встроенным UI, bootstrap/login, assets и API. Это ограниченный smoke, а не полная приёмка браузера и офлайн-сценариев.

CI 48168289548, 48168566167: категории и предыдущие тесты успешно. CI 48168566133: сборка и native smoke Windows/Linux успешно. По поручению владельца очищено рабочее дерево go-backend от PHP runtime; Laravel comparison теперь использует отдельный checkout закреплённого SHA. Полезные данные сохранены; seeders необходимо портировать из эталона. Новый CI после смены структуры ещё не подтверждён.

Category properties: полный GET /category/{model}/properties, рекурсивно по доступным предметам вложенных категорий, без дублей и чужих/удалённых свойств. SQLite и live fixtures добавлены; CI нового среза ещё не подтверждён.

После очистки CI 48170643929 выявил прямую зависимость TestManifestMatchesLaravelRoutes от удалённого routes/api.php. Исправлено: неизменяемый JSON-снимок 138 сигнатур из закреплённого SHA; обычные Go-тесты читают его, CI дополнительно проверяет фактический routes/api.php из отдельного checkout. Новый CI ожидается.

Store CRUD (6 routes, without contents): hierarchy, warehouse rights, parent-chain resource, UUIDv7/custom code creation and unbinding, existing image attachments and audit. SQLite v10 adds code and image_m2m_store; label_list FK is deferred until label schema exists. Intentional safeguards: no cycles or simultaneous parent/warehouse, destination create rights, edit rights for moved descendants, update all descendant root IDs, reject any visible store/item code conflict. This is stronger than legacy, documented in ADR-009. Store/item contents and complete code API remain. Tests authored, CI not yet verified.

Item properties domain preparation: validated original values, canonical duplicate detection, typed read conversion, scoped SQL lookup and transactional replacement. Tests include rollback, foreign properties, NBSP, decimal commas, numeric bounds, booleans and dictionaries. No item routes marked implemented yet: creation/update must include initial stock, coded quantities and partial writeoff rules in the same transaction. SQLite uses Go typed conversion from original values; SQL filtering/index implementation for these values is still pending. Deliberate validation tightening: reject overlong integers (PG typed column permits 18 digits) and nonfinite numbers instead of silently storing an unreadable value. CI pending.

CI 48171655117 / 48171655435: store CRUD and previous slices successful, including native builds. Added UUIDv7 code generation, orphan age summary/cleanup, code conflict listing and pagination (4 routes). Cleanup never touches bound codes or label-list codes. Conflicts count visible active distinct items and actual code groups (intentional fix to legacy grouped count/invisible rows). Preview PDF and full exact code search remain pending. New CI not yet verified.

CI 48172255824/48172255854: item property domain and native builds successful. Added common exact decimal arithmetic, partial spend/replenish, pieces calculation and explicit norm change. Pure tests cover single/multi properties, fractional repeated movements, insufficient stock and incompatible legacy representation (ADR-010). No public route claimed. New CI pending.

Item list/detail reads added (2 routes), filters category descendants/vendor/store, scope, ordered codes, typed properties, image metadata and partial stock totals; SQLite v11. Pagination generalized and bounded large page links. Partial data read uses exact decimal computation; no item mutations yet. Tests: SQLite item read, hidden owner, filter and partial total; live stable fields and pagination comparison (not full resource parity; PG typed generated columns fixture and nested store metadata still require expansion). New CI pending.

Stock movement journal: SQLite v12 with FK/check constraints, read list/detail/summary/item history (4 routes), owner scope, period/direction/comment filters, reversals flags, resource timestamps and transaction-only recordMovement helper. Rows of a visible operation remain intact as in legacy. SQLite comment LIKE has ASCII case-folding only; Unicode matching pending. Pagination filter query links need parity improvement. CI 48173316842/48173316865 confirmed decimal domain and portable builds. Item read and new journal CI not yet verified. No stock mutation routes claimed.

Item create/delete: transactional item, codes, properties, partial settings, attachments, initial movement and audit; code-count mode, UUID generation, owner/warehouse rights and soft delete. Intentional validation: negative quantities and simultaneous coded+partial mode rejected; partial settings require exactly one positive numeric norm. Existing item update and stock mutations are still pending. Test lifecycle/rollback/coded quantity/partial initial movement and live ordinary create/delete. New CI pending.

CI 48174093455/48174093497 confirmed item reads and portable binaries. CI 48174476816 failed movement live comparisons solely because Laravel formats UTC as +00:00, Go as Z; corrected to explicit offset, and journal pagination now preserves query filters and page metadata. CI 48174476818 portable success. Item write CI pending.

Norm change planning foundation: immutable calculation of keep/recalculate/custom for all configured properties, explicit missing-decision IDs, actual quantities/totals fit checks, preservation of retained stock, new setting full, and common quantity rejection when representation would lose stock. Pure tests added; not yet wired to item PUT. CI pending.

Item PUT integrated: field-presence patch, nullable fields, destination rights, code and property synchronization, exact norm decision previews, keep/recalculate/custom, transaction remainder and movement/audit updates. Partial/coded conflicts and incompatible multi-property quantities explicitly rejected; norm corrections split by direction rather than mixing incompatible signs (ADR-010). Ordinary quantity and coded changes record movements. Unit tests cover ordinary edits, preserved code, missing decision rollback, recalculation, rejected manual partial count and ownership. Live ordinary update scenario added; partial/custom full endpoint parity still needs expansion. CI pending.

CI 48175831437 and 48175831298: item update and native binaries successful. POST /operation implemented: scoped UUID variants, ambiguous code resolution, edit authorization, ordinary/coded/partial movement, exact simultaneous property batch, atomic stock/journal/audit, overdraw rollback. Coded replenishment requires new codes in card; unlike legacy, bare numeric replenishment cannot inflate code count. Combined property balances must fit legacy representation; impossible final states rejected. Tests and live ordinary movement added, new CI pending. Reversal and correction remain.

Selective operation reversal implemented: inverse delta against current stock, own source rows, current edit rights, per-row return caps, atomic combined partial return, duplicate selection rejection, reversal-of-reversal rejection, code restoration only when still free. Rejects coded replenishment reversal without selected code and changed incompatible accounting mode; safer than legacy silent code/quantity mismatch. Tests ordinary partial return after later replenish (10→0→5→9→15), over-return, final code restore, live ordinary reversal. New CI pending; full partial return parity pending.

Correction API: actual ordinary/partial quantities, shared signed batch calculation, mixed signs supported in one journal entry with predominant direction as legacy, reversal chooses each row's actual inverse direction (intentional fix to legacy mixed-correction reversal). Per-row audit uses actual direction. Reject duplicate items/properties, coded manual quantity, and impossible final representations. SQLite mixed correction/reversal test and live ordinary correction. New CI pending.

CI 48184790923: unit/repository tests passed, live parity failed on reverse HTTP status (Laravel 201, Go 200), causing fixture cleanup to be skipped and subsequent list total mismatch. Corrected response and test to 201. Portable CI 48184790579 passed. Recheck pending.

Contents tree and direct items (3 routes): scoped recursive CTE, cycle protection, retained deleted descendants, first images batched, 20-item preview, hidden/direct/subtree counts, full direct items, view permission for store and legacy edit for warehouse. SQLite test nested deleted branch, 23+1 items, permissions; live empty trees. CI pending. Performance on very large trees not yet measured.

Exact code search added: UUID variants, accessible active store priority, item collisions (owner, latest non-reversed replenishment, code id), free owned code with optional label set. SQLite v13 label tables/font/pivots/audit foundation; code label FK deferred until table rebuild (existing tests deliberately use placeholder IDs). Label CRUD/PDF still pending. CI 48190206447 found correction status also 201 in Laravel, fixed Go and tests. New CI pending.

Label preset CRUD (5 routes), system read-only preset, layout, font metadata, soft-delete preserving lists, owner scope and audit. SQLite v14 seeds 76 original font catalog entries and mini preset (187/page); this is metadata, not proof all fonts are supported by future Go PDF generator. Title uniqueness scoped to owner and system, avoiding cross-user leakage; numeric fields capped at 100000. Live CRUD/system test and SQLite lifecycle added. CI pending.

CI 48190780913/48190780878: successful on both DBs and portable, all 89 previous routes. Label lists (11 non-PDF routes) implemented: owner-scoped CRUD, nested preset including soft-deleted reference, visible item/store links, idempotent attach/detach, code counts and atomic UUIDv7 blank sheet generation (cap 10000). Soft delete preserves original printed codes. Nested resource field shape still requires broader live differential coverage; PDF not implemented. New CI pending.

CI 48191149128/48191149124 and 48191541681/48191541686: all 105 routes in latest checked slice and native binaries successful. Image domain foundation added: static SVG allowlist, exact original bytes, local root-scoped atomic blob storage, PNG/JPEG/WebP/AVIF codec registration and thumbnail fit/encoding. Pinned gen2brain/avif v0.6.0, gen2brain/webp v0.6.4 and x/image v0.32.0; portable build forces nodynamic. New go.mod/go.sum dependency checksums must be obtained from CI (local network unavailable); current CI may fail tidy diff intentionally until committed. Image routes not yet marked implemented. S3 adapter, DB metadata and HTTP integration still pending.

- Image API: 18 routes implemented, schema v15, local content-addressed storage, public originals and cached thumbnails; multipart upload, deduplication, edit permissions, alt, reorder, detach. CI pending. S3 adapter and logo/avatar integration remain. No automatic blob deletion yet.

- Vendor logo upload/removal and self-avatar upload implemented with 5 MiB limit, shared deduplication and audit. Total 126/138 routes in source. Added SQLite lifecycle test and native SVG upload/download smoke test. Old unreferenced image blobs deliberately retained until safe garbage collection is implemented. CI pending.

- General search migrated: permission-scoped item/storage results; SQLite Unicode literal OR matching, PostgreSQL legacy Hunspell + morph vector + trigram ranking when installed, fallback when fixture schema lacks those features. SQLite Cyrillic and owner isolation test added. PostgreSQL advanced search requires a real migrated schema integration test. 127/138 routes in source; CI pending.

- Trash counts, paginated listing and restore for 13 sections implemented (130/138 routes). Restore enforces ownership and reports unique-name conflicts without renaming. Count/list use consistent dictionary-value ownership including deleted parents. Permanent purge remains deliberately unported pending foreign-key/cascade review; user purge is prohibited by legacy contract. CI pending.

- Audit log listing, grouped statistics with timezone offsets, partial property summary and balance history implemented (134/138 routes in source). Owner scope applied to all reports; unlike the legacy unscoped balance query, history cannot be read across owners by ID. Balance includes original events and reversal events rather than erasing the original historical trajectory. Legacy norm-change payloads included. Password fields removed from historical snapshots/changes. CI pending; full PostgreSQL report parity still requires dedicated fixtures.

Purge route implemented (135/138): owner-only trashed records, atomic batch, no user purge, actual warehouse SET NULL semantics, preserve printed codes on label-list purge, block foreign-owned cascades and deletion of configured consumable property until explicitly detached. SQLite test covers cross-owner cascades, active/foreign records, warehouse/store/item survival and label code preservation. Full PG FK integration and new CI pending; latest 134-route CI 48194436784 / 48194436998 passed.

All 138 route signatures now have handlers, including three PDF routes. Pure Go DataMatrix vector generation, page/cell geometry, one-module quiet zone, adaptive Cyrillic TrueType text and embedded preserved font resources, scoped label-list/orphan selection, preview limit/count headers, audit. Standard Helvetica/Courier/Times map to Unicode DejaVu analogues; unsupported CID/Type1/symbol fonts and unrepresentable layouts/text return explicit errors rather than wrong output. New barcode/fpdf dependency checksums and CI are pending. PDF scanner/physical print comparison, real PostgreSQL schema, data import, S3 and release acceptance remain; 138 handlers is not 100% functional parity.

CI 48195107328 / 48195106912 confirmed purge and native binaries (135 routes). CI 48195633518 stopped at go mod tidy diff; downloaded dependency hashes are now committed exactly as emitted by Go. Added independent PDF verification: render at 300 DPI with Poppler, decode DataMatrix using ZXing-C++, extract Cyrillic text and confirm A4. Also added authenticated PDF generation to actual portable binary smoke test. These are CI-only dependencies. New CI pending.

Fixed workflow YAML insertion regression in bb2796f (the JS replacement interpreted a regex dollar followed by a quote). Re-enabled complete CI and explicit route coverage gate. PDF portable build 48195633513 passed; independent rendering test still pending.

Full PostgreSQL schema extraction workflow added: empty original reference with actual Hunspell dictionary, all frozen Laravel migrations, pg_dump normalized SQL excluding Laravel queue/cache/session tables, replay in independent DB. This is a migration-time reference tool only; Go-owned schema will be committed after successful extraction/replay. No production DB touched.

Repository layout: Go module moved to repository root, workflow paths and portable builder updated. Reused Git trees preserve every Go file and demo asset byte-for-byte, except explicit path/config/doc edits. Historical PHP assets separated into reference/images and reference/translations; morphology in assets/morphology; runtime fonts remain embedded in internal/labelpdf/fonts. Old empty public assets, duplicate original PDF resources, old SQL dump and standalone label fixture removed from current working tree, retrievable by pinned history. Module import identifier remains unchanged for now. CI for relocated root pending. This is a pre-release layout, not a declaration of final readiness.

Concurrent user commit 57f24a5 added a database dump. Preserved byte-for-byte at reference/migration/homestore_20261209_002536.dump. Not used or opened by automated tests; may contain private data and must not be embedded in the binary.

Added local PostgreSQL archive → SQLite import and Windows test startup script. Go schema initialized first; COPY data only, explicit generated-column exclusions, preserved IDs/sequences, counts and FK/integrity checks, live tokens replaced/revoked. Output is local data/test.sqlite (Git-ignored); public repo already contains source server dump, so no additional production-data artifact is published or used by CI. Original image blobs require separate migration. Synthetic importer tests added; actual dump has not yet been imported in the local environment.

2026-12-09: user reported import failure at image row 1. Laravel permits nullable path, sha256, mime; SQLite v15 required them. v16 rebuilds image preserving IDs, sequence and references and handles nullable metadata in Go reads. Import prefers current Go sources over a stale executable and reports safe constraint/column diagnostics. Regression tests added; actual private dump still not tested, CI pending.

2026-12-09: user import now reached validation with 22 dangling store.warehouse_root_id values. Verified the Laravel migration defines this as a derived indexed column without a FK, and Go uses it for warehouse visibility. Import rebuilds all cached roots from actual parent/warehouse relationships, including soft-deleted rows; rejects cycles, missing real links and conflicting warehouse assignments; reports repair count and retains strict FK/integrity checks. Synthetic tests added. Private source dump remains untested here.

2026-12-09: default Go HTTP port and Windows startup script changed to 8081 at the user's request (Docker occupies 8080). Explicit CI/test ports remain unchanged.

2026-12-09: user confirmed API health on port 8081, but IDE build lacked embedded SPA. Added `--frontend-only` mode to portable builder to generate ignored local embed assets without compiling an executable; existing portable build behavior retained. Local frontend generation and IDE restart still need verification.

Frontend source vendored into frontend/ from pinned HomeStore-WWW commit, static same-origin Nuxt build. Added config.json defaults and auto SQLite initialization for config-based launches; legacy explicit DSN stays isolated for import and CI. Host configuration has backup include_config=true and include_credentials=false. Configuration and console logger untested in CI; S3 and web administration not yet wired.

Backup credential policy split into independent include_db_credentials and include_s3_credentials flags, both default false; config inclusion defaults true. ForBackup takes two switches. Archived config with redacted secrets requires local credentials to be re-entered or preserved during restore.

S3 object adapter (SigV4 GET/PUT, path-style or virtual-host, bounded image reads, no redirects) wired to configured image backend. Mock HTTP round-trip test added; real S3 not verified. Backup API and UI follow.

Catalog navigation now pushes browser history rather than replacing it, resets results on route changes, ignores stale requests; category detail pages keyed by route path. Added scripts/build-frontend.py convenience entrypoint. UI browser tests not yet run.

System admin HTTP routes implemented: config read/write with secret redaction, explicit administrator ID (initially oldest active user), localhost/HTTPS only, local and S3 backup list/create/download, ZIP upload restore and optional config restore with current database/image destination preserved. Normal API calls are excluded during backup/restore. Changing database/storage/listen settings requires restart; image objects must be copied to the new storage separately. New routes outside Laravel contract. CI and UI verification pending.

System settings UI (server port, database, saved S3 profiles, image location, backup location/defaults) and /backups page committed. Administrator only; separate database/S3 credential options nested under config inclusion. Portable workflow now triggers on frontend changes. Added SQLite logical backup round-trip/rollback and administrator API tests. Current release remains experimental; no production database used.

Runtime configuration is JSON-only: removed DSN and file-base env overrides, DB/listen/files flags, updated isolated importer/native smoke/live CI launches. Console colors controlled by console_colors (default true); ordinary standard-library logging maps to INFO and fatal errors use explicit ERROR. Test harness env remains for test-only fixtures, not runtime. Frontend and new backup tests still require CI confirmation.

Config-only native smoke now covers adjacent default file creation, database initialization, admin/non-admin access, persisted settings, ZIP with image, restore and session revocation. Added isolated PostgreSQL API round-trip to CI after parity assertions; runs pending. Removed optional frontend API-base environment overrides; static UI is same-origin. Console color preference exposed in server settings.

Added single-user default and mode settings, local-only implicit actor, startup seeder, existing admin reuse, password check before multi-user restart, local host/origin restrictions and explicit multi-user test configs. Restore preserves local auth mode. Tests added; latest CI not yet verified.

Fixed distinct user-mode tab key to preserve the existing inventory operation mode; added test coverage for passwordless local startup, account ownership, nonlocal/cross-origin requests, profile password prerequisite, multi-user authentication, and existing owner reuse.

Added reproducible source formatting command, editor configuration and an isolated formatting workflow for go-backend. Formatter changes are committed separately; the workflow validates formatting, then checks Go/Python tests and static frontend build. Existing assets, fixtures and lock files excluded. Workflow outcome not yet verified.

Web server settings now support independent IPv4/IPv6 address and port fields. As requested, listener selection itself determines network access, without a separate LAN flag or dependence on single/multi-user mode. Default 127.0.0.1:8081; 0.0.0.0 permits direct connections from other devices, including passwordless single-user sessions. Browser origin and literal Host checks remain. Remote multi-user system administration still requires HTTPS. Restore preserves the listener host. Regression tests added; CI pending.

Shared checkbox presentation added in frontend/app/assets/checkboxes.css and loaded globally by Nuxt. Native inputs remain interactive: outlined rounded square with green tick, neutral unchecked border, indeterminate mark, visible keyboard focus, disabled state, light/dark palette and forced-colors fallback. Settings and restore labels use consistent spacing. No business logic or data changed. Static frontend build and browser visual verification pending.

Portable release output now uses build/<os>/ with arm64 in a separate subdirectory; frontend stays embedded, no duplicated assets or user data. Updated native smoke artifact path, Windows start script and import fallback. Existing runtime configuration/data are untouched. Native build CI pending.

Native Windows service hosting: SCM detection and lifecycle isolated in cmd/homestore/service_windows.go; normal console/Linux launch continues to use signals. No service installation/management buttons or commands. Service logs append beside the selected configuration in data/logs/homestore-service.log. Windows native service smoke test added; CI pending. Installer deferred: NSIS post-build step; service and desktop web shortcut checked by default, ordinary autostart checked by default but enabled only when service is unchecked.

Frontend changed to external static data/frontend for all OS targets. Build writes only binary and generated frontend; user configuration, DB, image files and backups are preserved. GoLand serves the repository's data/frontend, production resolves beside the executable independent of -config. PDF fonts remain embedded. Missing frontend intentionally permits API-only builds. Native smoke copies the distribution and verifies the actual frontend. CI pending.

Fixed /categories missing photos: tree projection had dropped images; list now preserves API image metadata and uses an ID map. ItemPhoto now uses its actual fallback URL and postpones image timeout until near viewport (long lazy-loaded lists previously expired before scrolling). Browser regression verification pending.

Added real Windows SCM smoke check in CI: registers isolated temporary service, exercises two start/stop cycles with HTTP and frontend checks, verifies graceful shutdown logs, then deletes service and temporary data. Artifact upload restricted to generated binary and frontend only. Latest CI pending.

Superseding previous Windows service plan: removed SCM hosting and native service smoke. Windows desktop mode, single-instance activation, background startup and tray log window replace it. Linux remains a conventional server executable. Installer will use ordinary per-user Startup shortcut only; no service registration.

NSIS installer integrated into Windows portable build, automatic unless --portable-only. Uses default multi-size icon generated from approved JPEG (256 source); optional lossless ICO override. Per-user install, desktop launcher and Startup options default checked, no SCM. Installer CI compiles automatically; native install smoke pending. Data/config excluded from packaging and preserved on update/uninstall.

Handle Explorer not ready at logon: show an accessible log window temporarily and retry notification icon registration, then hide it once the tray exists. Added conditional interactive desktop lifecycle smoke when Explorer exists in the runner session. Previous native console and cross-platform server CI passed; new installer CI pending.

Fixed reported native NSIS path failure (mixed separators) by passing full platform-native executable and frontend mask paths separately; UTF-8 NSIS input explicit. Windows release builds now run on Windows runners, and assert Setup.exe exists. Release-tagged executables always resolve config/frontend adjacent to themselves even if launched from a source checkout. Desktop smoke runs in isolated directory with explicit config. CI pending.

Updated default Windows icon to the approved colored scanner-and-shelves artwork, with a matching scanner-only variant for small icons (<64px). Both PNG blobs verified by Git object SHA; ICO builder preserves alpha and selects frames by size. Removed obsolete JPEG. Build/installer CI pending.

Externalized all PDF font assets (50 files including licenses, 21,410,990 bytes) to resources/fonts and packaged data/fonts. PDF rendering takes an explicit rooted FS; no arbitrary path loading, bounded font reads/decompression, missing fonts handled without taking down API. Barcode-only PDFs remain independent. Kept the compiled route/auth manifest and Windows executable resources. Portable/NSIS/dev build and smoke tests updated. Go dependency repair workflow also fixes PowerShell comma parsing in audit flags; validation pending.


## 2026-12-11 — PostgreSQL 19

- CI 48872037137 (2e1820d) полностью прошёл на PostgreSQL 19: версия, Go tests/vet, live parity на синтетических fixtures для PostgreSQL/SQLite, backup/restore, DataMatrix decoder, Windows/Linux CGO-free build. Исправлен старый вызов PDF renderer после вынесения шрифтов (22c3e59).
- CI 48872485327 (ab53f51) успешно выполнил все замороженные Laravel migrations и повторно развернул schema-only экспорт на чистой PostgreSQL 19 с оригинальным Hunspell. Экспорт содержит 34 прикладные таблицы и не содержит пользовательских данных.
- Встроена миграция Go PostgreSQL v1 из этого экспорта, системные шрифты/шаблон/миниатюры, транзакционная блокировка первого запуска, bootstrap и проверка целевой БД при сохранении настроек без записи. Существующую схему не переписываем и не присваиваем ей Go-версию автоматически. Поддерживаем 19.x; SQLite остаётся по умолчанию. На сервере без файлов Hunspell предусмотрен fallback на встроенный Russian Snowball; это отличие расширенного поиска.
- Добавлен тест чистой PostgreSQL 19: повторный запуск, каталог, bootstrap, откат, конкурентное списание, аудит, кириллица. Результаты CI новой Go-миграции пока не подтверждены. Полный upgrade существующей production-схемы и расширенные сценарии S3/backup ещё требуют отдельной приёмки.

- CI 48873653964 found invalid PostgreSQL function `to_regconfig`; fixed by checking `pg_ts_config` and `pg_ts_dict`. CI 48873972716 confirmed the clean PostgreSQL 19 migration and repository tests, including Cyrillic search, stock concurrency, audit and repeat startup. Extended full-schema backup/restore with simulated S3 HTTP storage and unrelated-database guard in 223d339; CI 48874129230 pending at documentation time.
