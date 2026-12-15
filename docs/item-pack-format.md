# HomeStore item pack v1

A non-destructive product interchange ZIP, separate from a database backup.
No database IDs, owners, stock, barcodes, locations, permissions or history are carried.
Import creates new cards with zero quantity and fresh identifiers/codes.

Limits: 1–1000 items, 64 MiB compressed and uncompressed ZIP, 20 MiB per binary asset, 4 MiB per JSON entry. Every referenced binary is stored once by SHA-256. No remote URLs or executable archive extraction.

Example manifest.json:

    {
      "format": "homestore-item-pack-v1",
      "items": ["items/BC547.json"],
      "catalog": [
        {"kind":"vendor","name":"Example Manufacturer"},
        {"kind":"unit","name":"V","detail":"volt"},
        {"kind":"property","name":"Collector-emitter voltage","detail":"float","unit":"V"}
      ]
    }

Example items/BC547.json:

    {
      "title": "BC547",
      "category_path": ["Electronic components", "Transistors", "Bipolar"],
      "vendor": "Example Manufacturer",
      "properties": [
        {"name":"Collector-emitter voltage","values":["45"]}
      ],
      "images": [],
      "files": []
    }

Optional title_print, vendor, category_path, properties, images, files can be omitted. Primary category path is an array of names from root to leaf, or [] for no category. Property values are strings and definitions in manifest.catalog use the existing catalog pack kinds (unit, vendor, property_group, dictionary, dictionary_value, property). Dictionary values reference the dictionary name and its text, not an ID. The property definition detail is the type (string/int/float/bool/dictionary).

Media records: {"sha256":"64 lowercase hex characters","name":"datasheet.pdf","description":"Optional text"}. Store the actual bytes at assets/<sha256>.bin. For images description is the caption; for files it is the attachment description. Order of images is preserved. No unused ZIP entries. Omit any section not being exchanged.

API: POST /api/item-packs/export with {"ids":[1],"options":{"categories":true,"properties":true,"vendor":true,"images":true,"files":true}} returns ZIP; POST /api/item-packs/preview with ZIP body is read-only. POST /api/item-packs/import accepts multipart archive and selection (JSON string):
{"options":{"properties":true,"vendor":true,"images":true,"files":true},"create_categories":true,"selected":[{"index":0,"category_path":["Radio components"]}]}.
Indices refer to manifest.items order. Preview exposes source paths and current destination category paths; import revalidates the archive and selection. Existing catalog rows are reused by name. Differences in descriptions and grouping do not block import. An incoming plain-text property without a unit can match an existing dictionary property, by name or explicit mapping. Its selected values reuse existing dictionary entries (exact or unique normalized match); missing values are added to the local dictionary, without changing its definition. Other incompatible property types, units or dictionaries are assigned a separate property (stable [import] suffix), without changing existing definitions. Missing catalog rows are created. Missing manufacturer description and logo may be filled; existing nonempty fields are preserved. New category paths are created only when allowed. Existing product cards are not updated in v1.

Optional item field `vendor_logo` uses the same media record format as images. When both manufacturer and images are selected, the referenced logo is exported and imported (only if the destination manufacturer has no logo). Manufacturer description is `detail` in the vendor catalog row.


## Shared catalogs and external assets

New exporters write manifest.catalog_file = "data/catalog.json" and put the shared array of catalog records there. Readers also accept the legacy inline manifest.catalog field; use either, not both. Categories remain name paths, and identical category paths are reused. manifest.vendor_logos is an optional object keyed by manufacturer name, with one asset record per manufacturer. A product can still have an explicit vendor_logo record.

An external asset can replace the embedded binary:
    {"name":"IRFZ44N.jpg","url":"https://example.com/IRFZ44N.jpg","description":"Product photograph"}

Optionally provide sha256 if the source hash is known; it will be verified after download. If url is present, do not include a corresponding assets entry. Files without url require sha256 and embedded bytes. External sources are fetched only during confirmed import, never during preview; all sources must be public HTTPS endpoints on port 443, with no credentials, and each redirect is validated. Downloaded files are persisted as ordinary local/S3 originals, not hotlinked. Export of imported media embeds the actual stored bytes. Repeated URLs within a single operation are fetched once; identical bytes share storage. Limits: 128 unique external URLs, 20 MiB per file, 64 MiB total binary bytes, 25 seconds per URL and 5 minutes total network time.

Import selection adds download_remote (default false for direct API callers; the UI explicitly offers it) and skip_unavailable (default false). If download_remote is false, external refs are skipped; if skip_unavailable is true, unavailable external refs are skipped and returned in warnings. Otherwise download failures stop the import before writing cards.

Catalog matching also compares manufacturer and property names case-insensitively with normalized whitespace when there is a unique matching record. Unit symbols remain case-sensitive. Ambiguous names are not automatically merged. True type/unit/dictionary incompatibilities are kept separate rather than reinterpreting values.

Progress: send a random hexadecimal x-homestore-pack-job header with the import (32–128 chars) and poll GET /api/item-packs/progress/{id} using the same account. Stages: reading, downloading, catalog, saving, committing; current/total count completed files or cards, not an estimated time. The import response remains authoritative for completion.

The import selection can also include `catalog_matches`: an array of `{ "kind": "vendor" | "property", "source": "archive name", "target": "existing local name" }`. The target must already exist and have compatible type, unit and dictionary for properties (plain text without a unit may also be mapped to a dictionary property). These per-import mappings never overwrite existing definitions. Ambiguous automatic matches require an explicit choice.

Cancellation: POST /api/item-packs/cancel/{id} using the same session as the import. The response `accepted: true` requests cooperative cancellation; wait for the import response before retrying. Downloads are interrupted; database changes roll back if cancellation is accepted before the atomic commit gate. Once committing starts, cancellation is refused. Content-addressed files already written to Local/S3 may remain unreferenced; cancellation never deletes shared originals. Closing the page is not a cancellation request.

`remember_matches: true` saves explicit catalog mappings per user after a successful import. Preview returns `saved_matches` for active compatible targets, selected by the UI. Selecting automatic matching with remembering enabled clears the saved mapping for that source. Property signatures include type, unit and dictionary. Mappings are database data included in full backups, never in product exchange archives.

Failed selected external attachments are queued transactionally when the user chooses to continue despite download failures. Intentionally disabled external files are not queued. The queue belongs to the importing account, targets the created product or local manufacturer ID, and survives restarts and full backups. `GET /api/item-packs/pending` lists up to 128 active entries (no source URLs are exposed in this list). `POST /api/item-packs/retry` accepts `{ "ids": [1,2] }` and the same optional job header for progress/cancellation; it downloads only stored URLs, rechecks ownership, attaches successful assets to existing targets and keeps failures queued. Existing manufacturer logos are not overwritten. `DELETE /api/item-packs/pending/{id}` dismisses only a queue entry, not the product or its files. Product exchange exports do not include the queue.

Product print titles: exporters omit `title_print`. Import accepts this field in legacy archives but intentionally ignores it, leaving the local print title empty so labels use the full product title. Existing product cards are not modified.
