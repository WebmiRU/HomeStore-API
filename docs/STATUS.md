# Rust: состояние переноса

0.1: базовый сканер, SQLite read-only. Коммит 597a942: CI Windows/Linux успешно.
Реорганизация 8c7b1e4: CI Windows/Linux успешно. Go сохранён в legacy/go.
0.2: исходный Nuxt обслуживается из frontend/.output/public или data/frontend. /scanner остаётся встроенным.
GET API: code/search, search, item, store, category, vendor, warehouse, unit, property-group, property, dictionary, dictionary/{id}/values, category/{id}/properties, system/session, system/access, user/{id}, option, health. Предметы: коды, фильтры, цепочки, свойства и частичные остатки для просмотра. Локальные оригинальные изображения (без генерации миниатюр). Запись не разрешена; неизвестные API возвращают 501/404. Тесты SQL и HTTP; CI проверяет сборку Windows/Linux и Nuxt build.

Ограничения: тестовый локальный профиль одного прямого владельца, без общей видимости и полноценной авторизации. Не реализованы PostgreSQL, S3, мутации, точная decimal-паритетность остатков, полная выдача всех Laravel API, миниатюры, настройки и журналы. Nuxt read-only режим обозначен на экране. Не считать весь UI готовым. Проверять реальные ответы на копии базы, включая пустые этикетки, дубликаты, deleted_at, права, фото и карточки. Следующий этап: авторизация и единая модель прав, репозиторий/миграции, parity-тесты; только затем транзакционные записи и аудит.
