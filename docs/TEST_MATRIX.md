# Матрица тестирования

Обозначения: «код» — тест написан, но прохождение не доказано; «план» — сценарий ещё не реализован. Не подменять доказательство запуском с пропущенными live-тестами.

| Группа | Обязательные сценарии | Состояние |
|---|---|---|
| Контракт | Инвентаризация всех 138 маршрутов, отсутствие пропущенных, 501 для неперенесённых | Код |
| HTTP | GET /health, JSON, статус, анонимный доступ на 135 защищённых маршрутах, невалидный токен | Код |
| Репозитории | SQLite и PostgreSQL, действительный/отозванный/истёкший токен, метаданные токена, единицы своего владельца, soft delete, счётчик свойств, пустой список | Код |
| Live parity | Laravel/PG против Go/PG: health, анонимные маршруты, невалидный токен, /unit/all и второй владелец, точный JSON | Код |
| Live parity SQLite | Laravel/PG против Go/SQLite с эквивалентными данными, login/logout и чтение единиц | Код CI |
| Схемы | Чистая БД, миграции вперёд, ограничения FK/unique/check, повторный запуск, обновление и импорт | План |
| Auth | Вход, выход, throttling, истечение, отзыв, bcrypt, изоляция пользователей, аудит и откат при ошибке | Код (откат SQLite; PG rollback и дополнительные случаи ещё нужны) |
| CRUD | Статусы, JSON, ошибки, null/отсутствие полей, сортировка, пагинация, дубли, soft delete, восстановление, итоговые строки и аудит | План |
| Доступ | Владелец/чужой, выдача/отзыв прав, наследование, отсутствие утечки в поиске и отчётах | План |
| Остатки | Начальные остатки, операции, частичные количества, коды, округление, отмена, повтор запроса, rollback, конкурентные списания без отрицательных остатков/потерь, инварианты и аудит | План |
| Файлы | MIME, SHA, размер, загрузка, SVG, миниатюры, привязки, удаление, S3/local, ошибки I/O | План |
| PDF | Число этикеток, размеры, текст и кириллица, машиночитаемые коды, семантическая проверка | План |
| Поиск общий | Кириллица и регистр, подстрока, код, фильтры, сортировка, права; одинаковый обязательный минимум | План |
| Поиск расширенный | PostgreSQL: морфология, опечатки, ранжирование как в Laravel; SQLite: допустимое отсутствие этих свойств | План |
| Backup/restore | Целостность снимка БД и файлов, восстановление, смена БД с сохранением основных данных | План |
| Сборка | Windows/Linux CGO=0 | Код CI |
| Приёмка | Реальный фронтенд, Windows 10/11 без runtime, LAN, офлайн, обновление | План |

## Правила сравнения

Три отдельных окружения: Laravel/PostgreSQL, Go/PostgreSQL, Go/SQLite. Эквивалентные исходные данные, отдельные БД и файловые каталоги. Для изменяющих операций проверять не только HTTP, но и конечное состояние БД, связи, журнал, отсутствие частичной записи и состояние файлов. Токены проверять по форме и поведению, даты — по правилам формата и контролируемому времени, новые ID — через явное сопоставление между сценариями. Не исключать все даты или ID глобально. Для конкурентных тестов проверять инварианты вместо порядка исполнения. Никаких исключений для основных складских функций.

Первый срез CI прошёл (48161523663). Новые auth-тесты и SQLite live parity добавлены, пока не подтверждены новым CI. Сравнение auth включает форму токена, полный user JSON, ошибку пароля ru/en, отсутствие password, дальнейший доступ и отзыв; состояние — счётчики токенов и аудита, SQLite payload и rollback. Не считать покрытием всю схему.

Добавлены: lifecycle unit на SQLite (владение, дубли, обновление, soft delete, связи, повтор названия, аудит), live detail/create/update/delete, gateway SPA/API routing. PostgreSQL/SQLite live parity и сборка ещё не подтверждены. Большие окна пагинации и все validation cases требуют дополнительных сценариев.

Настройки option: defaults/merge/изоляция/отсутствие повторного аудита — SQLite test; live GET/PUT, частичное обновление, дедупликация меню и возврат к дефолтам — код. Полная матрица ошибок/EN и сравнение audit payload остаются. Новый CI не подтверждён.

Группы свойств: SQLite lifecycle (владелец, уникальность, счётчики, soft delete и сохранение связи, аудит), live compare create/update/read/delete. Добавлена схема v4. Проверки CI не подтверждены.

CI 48164309513 — успешен (auth/unit/options). Dictionary: SQLite atomic creation/duplicate rollback, ownership, cross-parent rejection, cascade soft delete/audit; live CRUD и nested values lifecycle. Новый CI не подтверждён, точные ошибки и дополнительные поля в ответах ещё проверить.

CI 48164707501 успешно завершился для property-group. Property: SQLite lifecycle, owner references, duplicate, deleted relation, change type, soft delete; live /property/all and lifecycle. Проверки полного JSON/error parity, item_property typed values, аудит требуют расширения; новый CI не подтверждён.

CI 48165217108 успешен для dictionaries. User: SQLite bootstrap/duplicate/bcrypt/cross-account deny/soft delete/token rejection/audit secret redaction, live read/create/self-update and explicit 403 in Go; independently seeded reference DBs. Новые проверки не подтверждены.

Warehouse/access: SQLite owner, implicit view, grant union, edit vs delete, unauthorized transfer/revoke, soft delete; live создание/выдача/редактирование/отзыв/удаление. Новый CI не подтверждён, содержимое склада и каскад store/item pending.

Vendor: SQLite lifecycle, duplicate, cross-owner, nullable description, reuse title after soft delete, audit; live CRUD на двух БД. Новый CI не подтверждён; логотипы отдельно.

CI 48167124501: warehouse/access успешно. Category: SQLite дерево, дубли, запрет цикла, cross-owner, откат при неверном изображении, счётчик видимых items и каскадное удаление без потери предметов, аудит; live lifecycle. Новый CI не подтверждён.

CI 48167799314: vendor успешно. Portable native smoke добавлен: запуск скачанного EXE/ELF в новом каталоге, bootstrap SQLite, /api/health, HTML, встроенный asset, deep link, login и основные пустые справочники. Новый CI не подтверждён; браузерный E2E, stock и файлы остаются.

CI 48168289548/48168566167: категории и предыдущие срезы прошли. CI 48168566133: native Windows/Linux smoke прошёл. Перенос Laravel reference в отдельный checkout не меняет сценарии сравнения; новый CI ожидается.

Category properties: SQLite descendant traversal, deduplication, cross-owner rejection, unrelated/hidden item exclusion and deleted child; live non-empty fixtures on both databases. CI pending.

Store: SQLite UUIDv7, explicit code, duplicate visible conflict and rollback, nested rights, forbidden destination/cycle, root propagation, stale grant rejection, unbind, soft delete preserves items; live standalone CRUD/code. Native build and real PG schema tests remain pending for this slice.

Item property domain: pure normalization/typed values and SQLite transactional replacement with rollback; no public item route yet. Exact extreme float formatting and PG generated-column equivalence need further tests. CI pending.

CI 48171655117 + 48171655435 successful: store CRUD, both DB parity and native builds. Codes: SQLite orphan age and delete safety, label/foreign/attached preservation, visible shared conflicts, dedup and pagination; live UUID shape, orphan responses, conflict data/group total. New CI pending.

Partial domain: 2×1000 → spend 1100 → spend 900 → replenish 1100; repeated 0.1 without drift; 40001/10000→5; multi reasons; overdraw and unrepresentable state reject; norm keep/recalculate. Pending CI and live stock persistence tests.

Item read: SQLite fixture with two pieces, remaining 800/1000, total 1800, code ordering, typed value, category descendant filter, foreign item exclusion; live selected stable detail fields and list metadata. No claim of full JSON parity yet. CI pending.

Movement journal: SQLite lifecycle, owner scope, summary, direction filter and rollback; live fixture detail/summary/filter and list/history row equivalence. Mixed-owner operation remains whole as legacy. Full pagination/query links and Unicode filter tests pending. CI pending.

Item create/delete tests: SQLite partial initial stock, reused label identity, failed image transaction rollback, dedup codes/coded quantity, foreign delete and history preserved; live create/history/delete. Pending CI; full mutation parity and initial partial/coded live tests need expansion.

Item reads CI 48174093455 successful. Movement CI 48174476816 reported only timestamp string mismatch in live detail/list/history; fixed exact offset format and added filtered pagination metadata. Recheck pending.

Norm change domain: mandatory decision, preserve 1900 ml via recalculate 2→4 pieces, keep count, custom actual, invalid actual, and incompatible multi-property count rejection. CI pending.

Item update: ordinary quantity and journal, omitted code preserved, norm preview rollback, recalculate preserves total, manual partial count rejected, foreign access denied; live ordinary update and two history movements. Full partial/custom differential fixtures still pending.

CI 48175831437 + 48175831298 passed item update and portable. Operation: SQLite multi-row rollback, private code rejection, repeated same-item stock, audit, final coded release, partial stock, exact combined property batch; live ordinary writeoff. Concurrency and full partial/code differential fixtures remain pending. New CI pending.

Reversal: SQLite current balance rather than old snapshot, incremental partial returns and cap, final released code restored; live ordinary selective reverse. Pending combined partial/coded collision/concurrency full coverage. CI pending.

Correction: mixed ordinary balances 10→5 and 10→13 then reversal restores both to 10, not the legacy global sign; live ordinary correction. Signed partial batches supported; mixed partial and full reversal live tests pending.

Correction/reversal CI 48184790923: live reverse returned 201 from reference, test incorrectly expected 200, subsequent fixture cleanup skipped. Corrected Go status and test; native portable 48184790579 succeeded. Recheck pending.

Contents: nested deleted branch, preview cap and counts, full direct list, owner/view/edit permissions SQLite; live empty warehouse/store trees and item list. Nonempty live tree and image fixtures pending.

Exact code: SQLite collision priority, UUID equivalence, blank label link, foreign code denied; live blank/orphan/not-found/length and collision order. Correction HTTP 201 fixed after CI 48190206447. New CI pending.

Label presets: SQLite seeded system layout 187, protected update/delete, custom layout 26, owner scope, duplicate title, update, soft delete preserves list; live system resource and CRUD. CI pending.

Label lists: SQLite attach idempotence, foreign owner rejection, detach, blank 187 UUIDv7 bare codes and search linkage, soft-delete preserves codes; live list read, CRUD attach/detach and blank count. Nested resource parity and PDF pending. CI pending.

Image foundation: static SVG safe sample and active/external/DTD/CSS/trailing-root rejection; original byte equality, PNG source → actual AVIF/WebP/JPEG and crop/no-upscale dimensions, local root path/traversal. CI pending, not full upload parity.

Purge route implemented (135/138): owner-only trashed records, atomic batch, no user purge, actual warehouse SET NULL semantics, preserve printed codes on label-list purge, block foreign-owned cascades and deletion of configured consumable property until explicitly detached. SQLite test covers cross-owner cascades, active/foreign records, warehouse/store/item survival and label code preservation. Full PG FK integration and new CI pending; latest 134-route CI 48194436784 / 48194436998 passed.

All 138 route signatures now have handlers, including three PDF routes. Pure Go DataMatrix vector generation, page/cell geometry, one-module quiet zone, adaptive Cyrillic TrueType text and embedded preserved font resources, scoped label-list/orphan selection, preview limit/count headers, audit. Standard Helvetica/Courier/Times map to Unicode DejaVu analogues; unsupported CID/Type1/symbol fonts and unrepresentable layouts/text return explicit errors rather than wrong output. New barcode/fpdf dependency checksums and CI are pending. PDF scanner/physical print comparison, real PostgreSQL schema, data import, S3 and release acceptance remain; 138 handlers is not 100% functional parity.

CI 48195107328 / 48195106912 confirmed purge and native binaries (135 routes). CI 48195633518 stopped at go mod tidy diff; downloaded dependency hashes are now committed exactly as emitted by Go. Added independent PDF verification: render at 300 DPI with Poppler, decode DataMatrix using ZXing-C++, extract Cyrillic text and confirm A4. Also added authenticated PDF generation to actual portable binary smoke test. These are CI-only dependencies. New CI pending.

## PostgreSQL 19, 2026-12-11

- CI 48872037137: Go unit/repository, fixture PostgreSQL/SQLite live parity, logical backup/restore, DataMatrix decoder and CGO-free builds passed.
- CI 48872485327: frozen Laravel migrations with original Hunspell and schema-only replay on clean PostgreSQL 19 passed.
- CI 48873972716: clean Go initialization, catalog, bootstrap, repeated initialization, atomic/concurrent stock writeoff, audit and Cyrillic search passed.
- CI 48874129230: extends the isolated initialization test with rejection of unrelated databases, full 34-table archive, image roundtrip via simulated S3 HTTP service, and failed-restore rollback; pending at documentation time. Real external S3 and production-data migration are not certified by these tests.
