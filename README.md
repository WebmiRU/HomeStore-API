# HomeStore — Go

Экспериментальная ветка переноса серверной части HomeStore на Go. Один сервер для Windows/Linux, SQLite/PostgreSQL, встроенный Nuxt/Vue.

- [Разработка и запуск](go-backend/README.md)
- [Текущее состояние](go-backend/docs/STATUS.md)
- [План переноса](go-backend/docs/MIGRATION_PLAN.md)
- [Архитектура](go-backend/docs/ARCHITECTURE.md)
- [Матрица тестирования](go-backend/docs/TEST_MATRIX.md)

```powershell
python go-backend/scripts/build-portable.py --os windows
```

Node/npm, Python и Go требуются на машине сборки, не на машине пользователя. Текущая версия не готова для рабочих данных.

## Сохранённые данные

- `demo_data/`: исходные каталоги электроники, крепежа и продуктов с JSON и SVG.
- `database/migrations/images/`: исходные демонстрационные изображения и mappings.
- `resources/pdf/`: ресурсы шрифтов и лицензии для будущего переноса этикеток.
- `.kube/postgresql/`: словарь и правила русской морфологии.
- `lang/`: переводы.
- `backup.sql`, `test_100_labels.json`: существующие данные для последующего анализа/переноса, не загружаются автоматически.
- Определения прежних PHP seeders и миграций остаются в замороженном [эталоне Laravel](https://github.com/WebmiRU/HomeStore-API/tree/591cf04ef98add424de5de6218d27267239c2093) и истории Git; их данные будут извлекаться в Go/JSON по мере переноса.

PHP, Composer, старые Docker/Kubernetes deployment manifests и Laravel runtime удалены из рабочего дерева Go-ветки. CI сравнительных тестов получает отдельную копию эталона по фиксированному SHA; для Go-сборки PHP не нужен. Ветки dev/master не меняются.
