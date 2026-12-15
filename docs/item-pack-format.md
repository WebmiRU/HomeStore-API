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
Indices refer to manifest.items order. Preview exposes source paths and current destination category paths; import revalidates the archive and selection. Existing catalog rows are reused by name. Differences in descriptions and grouping do not block import. Incompatible property types, units or dictionaries are assigned a separate property (stable [import] suffix), without changing existing definitions. Missing catalog rows are created. Missing manufacturer description and logo may be filled; existing nonempty fields are preserved. New category paths are created only when allowed. Existing product cards are not updated in v1.

Optional item field `vendor_logo` uses the same media record format as images. When both manufacturer and images are selected, the referenced logo is exported and imported (only if the destination manufacturer has no logo). Manufacturer description is `detail` in the vendor catalog row.
