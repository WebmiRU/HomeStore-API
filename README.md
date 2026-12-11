# HomeStore Go — migration branch (experimental)

Reference Laravel commit: `591cf04ef98add424de5de6218d27267239c2093`. PHP code is retained in the pinned historical reference, not in this branch's working tree. CI checks it out separately for parity tests. Do not deploy the Go server or connect it to production data yet.

Go is the primary project in this branch: `go.mod`, `cmd`, `internal`, `scripts`, `docs` and `testdata` live at repository root. `demo_data` and `assets` contain reusable project data; `reference` contains legacy non-executable reference materials. The pinned original PHP revision is fetched separately only by comparison CI.

## Migration documentation

- [Development rules](AGENTS.md)
- [Architecture and database parity decisions](docs/ARCHITECTURE.md)
- [Migration plan](docs/MIGRATION_PLAN.md)
- [Current status, blockers and next steps](docs/STATUS.md)
- [Test matrix](docs/TEST_MATRIX.md)

SQLite and PostgreSQL must provide the same core functionality. Differences in advanced text search are explicitly allowed; never disable inventory, permissions, exact code lookup or other core operations based on database choice. Update these documents with each migration milestone.

## Implemented API and remaining release work

All 138 reference route signatures now have Go handlers. This is implementation coverage, not proof of full functional equivalence. The last confirmed CI covered 135 routes, including purge. The new label PDFs use vector DataMatrix, external TrueType font resources and adaptive text; independent scanner and PDF checks are added to CI.

- SQLite and PostgreSQL use common business logic; advanced search may differ.
- Images use local or configured S3 content-addressed storage. Existing objects are not automatically migrated.
- SQLite v16 and PostgreSQL 19 v1 initialize automatically on config-based launches. Existing PostgreSQL HomeStore schemas are checked without rewriting them. Logical backup/restore is implemented; full existing-schema acceptance remains.
- Documented differences include unrepresentable multi-property stock combinations, stricter ownership/cascade checks, and Unicode font substitutions.
- Native Windows/Linux build includes web UI and fonts; no PHP/Node/Docker required at runtime.

## Build and tests

Go 1.27 or newer; from the repository root:

```sh
go mod tidy
go test ./...
go vet ./...
CGO_ENABLED=0 go build ./cmd/homestore
```

Dependency checksums are committed. SQLite integration tests use an in-memory fixture, PostgreSQL integration tests use temporary tables and require an isolated DSN:

```sh
HOMESTORE_TEST_POSTGRES_DSN='postgres://.../homestore_test?sslmode=disable' go test ./... -count=1
```

Use a dedicated fixture database only. PostgreSQL uses the existing Laravel schema. SQLite has a versioned initial schema for the migrated slice (`-init-sqlite`), not the full production schema. PostgreSQL 19 has a Go-owned initial schema generated from the frozen reference; historical existing schemas are not modified automatically. Test fixtures are deliberately limited. Set the isolated database in a separate JSON config and run `go run ./cmd/homestore -config path/to/config.json`. For SQLite use a file URI with `_pragma=foreign_keys(1)&_pragma=busy_timeout(5000)`; WAL will be enabled in the production migration/initialization phase.

## Live comparison (not a mock)

Run the original Laravel API and Go API against separate copies of the same populated fixture database, including one valid bearer token per backend. URLs are API roots (Laravel registers /health and /unit/all without /api prefix). Set:

- HOMESTORE_LARAVEL_URL
- HOMESTORE_GO_URL
- HOMESTORE_LARAVEL_TOKEN
- HOMESTORE_GO_TOKEN

Run `go test ./internal/api -run TestLiveParity -v -count=1`. Every protected route is compared for anonymous access, and health, invalid token, authenticated unit collection, login validation (ru/en), login user resource, token shape, logout and revoked-token behavior are compared. Fixture login is a@example.test / fixture-password (test only). Use non-empty fixtures with two owners, deleted records, active/deleted properties. No global exclusion of IDs, timestamps or business data. Tests skip visibly when live servers are absent; that is not parity evidence.

For full release readiness run `HOMESTORE_RELEASE_GATE=1 go test ./internal/api -run TestReleaseCoverage`. Route coverage should pass once the latest CI is green; it is not the final release acceptance gate. For each new port add live success/error scenarios and state comparisons, not only mark a route implemented. Expand gate to require scenario coverage and executed live suite before release.

## Original migration stages (historical)

1. Port login, logout, token throttling, user resources and audit atomically; test sessions, expired/revoked tokens, password hashes, permissions.
2. Port CRUD, soft deletion, owner scope, validation, duplicate handling, audit payloads and pagination; compare responses and resulting DB rows with Laravel.
3. Port inventory operations, reversals, partial writeoffs, concurrent writes, rollback, decimals, access grants. Exact invariants on both databases. SQLite single-writer transactions and busy handling; never silently lose writes.
4. Port files (S3/local), SVG safety, thumbnails, PDF and barcode rendering; compare MIME, bytes where deterministic, and semantic PDF output.
5. Search interface: PostgreSQL preserves current tsvector, pg_trgm, Hunspell and morph functions. SQLite may use simplified Unicode-aware substring/FTS search. Explicit capability flags; tests distinguish expected search differences from regressions.
6. Versioned SQLite migrations, PostgreSQL schema ownership, data importer and backup/restore. Build test on clean Windows and Linux with CGO disabled; embed frontend only after API parity.

Do not rewrite historical Laravel migrations, and do not share live databases between the two implementations while mutations are being compared.

CI workflow `go-backend.yml` runs tests with both drivers, compiles Windows/Linux without CGO, and compares actual HTTP responses against two separately seeded PostgreSQL fixture databases. The minimal fixture SQL tests only the migrated slice; it is not evidence that the whole production schema is portable. Optional second-owner tokens exercise isolation in live comparisons.

2026-12-09: CI now also initializes and seeds a separate SQLite database, compares it against Laravel/PG, and checks revoked token/audit counts. Auth rollback tested on SQLite. Go-only login throttling is in-process; multi-instance shared throttling, complete validation parity, avatar file serving and PostgreSQL migration ownership are still pending. Image URLs now use the same-origin Go file gateway.

## Portable build

Requires Go, Python 3, Git and Node/npm on the **build machine only**. From repository root:

```powershell
python scripts/build-portable.py --os windows
python scripts/build-portable.py --os linux
```

Optional --frontend PATH copies another local checkout; otherwise it builds the bundled frontend/ directory. Builds in a temporary directory, forces SPA mode and same-origin API, places generated Nuxt assets in data/frontend and compiles without CGO. Output: `build/windows/HomeStore.exe` or `build/linux/homestore` (macOS: `build/darwin/homestore`). Non-default architectures are placed in a subdirectory, e.g. `build/linux/arm64/homestore`. Copy the executable and its adjacent `data/frontend/` and `data/fonts/` directories together. Fonts and their licenses are shipped as external compressed resources from `resources/fonts/`, not embedded in the binary. Missing fonts disable text labels but barcode-only PDFs still work. The development build may use source fonts in a checkout; release builds always read the adjacent `data/fonts/`, independent of the selected config file. Both directories are managed program resources replaced on update; other user data is preserved. The build never copies the working config or database. GitHub Actions also builds these experimental artifacts and runs a native Windows/Linux smoke test. API-only builds still work without frontend assets. This is an experimental artifact until release coverage and real offline smoke tests pass. Runtime DB and user files remain separate. PostgreSQL requires its own server.

## Initial local test account

Use a new SQLite file. Configure SQLite in config.json, then run the binary with -bootstrap-user -name NAME -email EMAIL. Password is read from stdin; use a private pipe and do not put real passwords in shell history. This creates a first account and initializes the partial SQLite schema; repeat attempts refuse to replace any existing account. Start the server normally afterward. Default warehouse provisioning and full first-run wizard remain pending. User administration deliberately denies cross-account update/delete until roles are agreed; avatar upload is implemented.

## Test with the server snapshot locally

See [SQLite import and start instructions](docs/SQLITE_TEST_IMPORT.md). From the repository root run `python scripts/import-postgres-to-sqlite.py`, then `powershell -ExecutionPolicy Bypass -File scripts/start-sqlite-test.ps1`. The private local `data/test.sqlite` is excluded from Git. Existing DB files are never overwritten. Actual server dump must not be used by public CI.

The Go server listens on `127.0.0.1:8081` by default. Change `listen` in config.json if needed.

## Run the full web application from GoLand

Prepare the bundled frontend from the repository root: `python scripts/build-frontend.py`. Node.js/npm and Git are required for preparation only. Generated assets and PDF fonts are placed in the Git-ignored `data/frontend` and `data/fonts` directories; no Go rebuild is needed for frontend changes. Stop and rerun the `cmd/homestore` GoLand configuration; the server log should say `Frontend available`. Open http://127.0.0.1:8081/. Repeat frontend preparation when the frontend changes. For an independent portable release, continue using `python scripts/build-portable.py --os windows`. The SQLite database is not changed by either build.

## Application configuration and backups

All runtime settings are read from config.json; no HomeStore environment variables or DB/listen/files command-line overrides are supported. In GoLand set the working directory to the project root and program arguments to `-config config.json`. On first launch the configuration is created automatically. The normal executable uses config.json beside itself. Relative paths resolve beside the config, not the current directory. Defaults: SQLite data/database.sqlite, HTTP 127.0.0.1:8081, images data/files, backups data/backups. On an existing imported test database set database.sqlite_path to data/test.sqlite **before** the next ordinary start. Never rename or overwrite the imported file just to switch settings. For a new empty database, create the first user using -bootstrap-user (password read from stdin); it becomes the administrator. Existing databases default to the lowest active user ID; admin_user_id can be assigned explicitly by the local operator in config.json. Keep that ID valid after database changes.

The settings UI is available to the configured administrator. In multi-user mode remote system administration requires HTTPS; in single-user mode the configured listener controls network access. SQLite paths and PostgreSQL connection settings, IP address and port, image storage and saved S3 profiles are configurable. Database/listener/image storage changes require restart; backup location changes apply immediately. Switching databases or storage does not copy data. PostgreSQL requires an existing compatible application schema. For local or S3 backups the single ZIP contains versioned manifest.json, data/*.json and optionally original images (thumbnails are regenerated), plus optional config.json. Config inclusion defaults on; database and S3 credentials are independent opt-ins, both off. Backups contain password hashes and private data even with those flags off. Keep config and backups outside Git and restrict permissions. Restore replaces data in a compatible schema, validates archive entries and checksums, and revokes sessions. Optional config restoration keeps the active DB/image destination, so it cannot silently redirect restored data; redacted S3 secrets may need re-entry. Back up current data first. Limits: 4 GiB archive, 64 MiB per JSON table, 256 MiB total JSON. Real S3/provider and full PostgreSQL-schema round-trip tests remain necessary.

## Operating mode

`single_user_mode` defaults to true, configured in Settings → Mode (separate from inventory operation mode). On a fresh database the startup seeder creates Пользователь (`local@homestore.invalid`, no password); existing configured administrator or oldest active account is reused without altering data ownership. No bearer token is issued or required in single-user mode. Network access is determined by the listener IP independently of authentication mode. Settings → Web server allows selecting the listening IP (default 127.0.0.1) and port. Set 0.0.0.0 to listen on all IPv4 interfaces, or specify an assigned IP. No additional LAN setting is needed. The passwordless API rejects cross-origin requests, proxy headers and nonliteral Host names other than localhost. All reachable clients have full passwordless access; use trusted networks only and never port-forward this mode. Changes require restart. Remote multi-user system administration still requires HTTPS; local access via a server interface address is supported. To enable multi-user mode, first set a password (and optionally email) in the profile, uncheck Single-user mode, save, and restart. Existing account and inventory remain intact. The setting is stored in config.json; an archived config never silently changes the active authentication policy during restore. Explicit `-init-sqlite` only migrates schema for imports, and `-bootstrap-user` remains available for an empty database before normal startup. Multi-user CI fixtures set single_user_mode=false explicitly.

The listener remains stored as `listen` in config.json (for example `0.0.0.0:8081`); no additional LAN flag is used. Use the actual host's LAN IP, not 0.0.0.0, in client browsers. Configure the OS firewall for the trusted private network if necessary. Restore retains the current listener host and authentication mode.

### Windows desktop mode

The release EXE starts in the Windows notification area and opens the default browser once the HTTP listener is ready. Launching the same installation again signals the existing server to open its actual address instead of starting another server. The tray menu opens the UI, shows/hides the HomeStore log console, opens the installation folder, and exits gracefully. `-background` starts in the tray without opening the browser; `-console` keeps a headless console for diagnostics; `-quit` requests a graceful stop of the current user's instance. GoLand and direct `go build` default to normal console mode unless built with `desktop`. Linux is unchanged. Windows SCM hosting is no longer supported. Remove any previously manually registered HomeStore service before upgrading.

### Windows installer

Install NSIS 3.x on the build machine (Windows: standard NSIS installation or makensis on PATH; Debian/Ubuntu: `sudo apt install nsis`). `python scripts/build-portable.py --os windows` automatically builds `build/windows/HomeStore.exe`, `data/frontend/`, `data/fonts/`, and `HomeStore-Setup.exe`. `--portable-only` skips installer creation. `--icon PATH` overrides the default multi-size scanner artwork. The installer uses a per-user LocalAppData directory, desktop launcher and ordinary Startup shortcut selected by default. It registers uninstall information in HKCU, stops only its own server on upgrade/uninstall, preserves configuration and data, and does not install a service. The desktop launcher runs the EXE rather than a fixed URL, so it starts the server when necessary and respects the configured IP/port. Existing old versions without -quit may need to be manually stopped and their old executable replaced before running the new installer. Unsigned EXE/installer may trigger Windows SmartScreen.

## PostgreSQL 19 initialization

Create an empty PostgreSQL 19 database (not a cluster/database shared with another application), grant the HomeStore connection role CREATE privileges on the database and public schema, and configure the connection in config.json or System Settings. Restart HomeStore or run `HomeStore.exe -config config.json -init-postgres`. The initial schema and system catalog are embedded and installed transactionally. Existing HomeStore databases are checked but not migrated from historical Laravel revisions automatically. `-bootstrap-user` works on both engines. In single-user mode the existing local-account initialization is used.

For exact legacy Hunspell search install `assets/morphology/ru_RU.aff` and `ru_RU.dic` on the PostgreSQL **server** under `$(pg_config --sharedir)/tsearch_data/ru_ru.affix` and `ru_ru.dict` before the first initialization. If files are absent, built-in Russian Snowball plus custom root-vector and pg_trgm search are used; advanced search ranking can differ. The database server must allow the trusted pg_trgm extension. Data is not copied automatically when changing database engines. Never run experimental builds on live data without a verified backup.
