# Legacy reference data

These files are retained for data migration and comparison, not for execution by the Go server.

- images: original demonstration images and mappings, moved from database/migrations/images.
- translations: original translation data.
- The full Laravel code, original PDF font catalog, SQL dump and old test fixtures remain retrievable from the pinned original commit 591cf04ef98add424de5de6218d27267239c2093 and Git history. Do not use the historical dump as a Go production migration.
- Useful active catalog data are in demo_data; Russian morphology dictionaries are in assets/morphology; PDF runtime fonts are embedded in internal/labelpdf/fonts.

No PHP source or runtime configuration is needed in this working tree.

- migration/homestore_20261209_002536.dump: user-provided database snapshot, preserved unchanged. Treat as private data, never include in build artifacts or CI logs.
