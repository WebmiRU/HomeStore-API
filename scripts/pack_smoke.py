"""HTTP contracts for portable data packs on both engines."""
import copy
import hashlib
import io
import json
import urllib.error
import zipfile


def pack(paths):
    out = io.BytesIO()
    with zipfile.ZipFile(out, "w", compression=zipfile.ZIP_DEFLATED) as z:
        z.writestr("manifest.json", json.dumps({
            "format": "homestore-data-pack-v1",
            "entities": ["categories"], "category_count": len(paths)}))
        z.writestr("data/categories.json", json.dumps(paths, ensure_ascii=False))
    return out.getvalue()


def exercise_packs(request):
    paths = [["Pack smoke", "Болты"], ["Pack smoke"]]
    data = pack(paths)
    def post(action, body):
        return json.loads(request("/api/data-packs/" + action, body, "POST", "application/zip"))
    before = request("/api/data-packs/categories")
    preview = post("preview", data)
    assert preview["create"] == 2 and preview["match"] == 0, preview
    assert request("/api/data-packs/categories") == before, "Preview wrote data"
    result = post("import", data)
    assert result["create"] == 2, result
    assert post("import", data)["match"] == 2
    exported = request("/api/data-packs/categories")
    with zipfile.ZipFile(io.BytesIO(exported)) as z:
        assert set(z.namelist()) == {"manifest.json", "data/categories.json"}
        rows = json.loads(z.read("data/categories.json"))
        assert all(path in rows for path in paths)
    assert post("preview", exported)["create"] == 0
    for invalid in [b"broken ZIP", pack([["Orphan", "Child"]]), pack([["Repeat"], ["Repeat"]])]:
        try:
            post("import", invalid)
        except urllib.error.HTTPError as e:
            assert e.code == 422, (e.code, e.read())
        else:
            raise AssertionError("Invalid pack accepted")
    assert request("/api/data-packs/categories") == exported
    print("Category pack preview, export, merge, repeat and rejection passed.", flush=True)

    def archive(format_name, entities, entry, rows, count):
        out = io.BytesIO()
        with zipfile.ZipFile(out, "w", compression=zipfile.ZIP_DEFLATED) as z:
            z.writestr("manifest.json", json.dumps({
                "format": format_name, "entities": entities, "count": count}))
            z.writestr(entry, json.dumps(rows, ensure_ascii=False))
        return out.getvalue()

    def checked(kind, data, count):
        preview = post(kind + "/preview", data)
        assert preview["create"] == count and preview["conflict"] == 0, preview
        assert post(kind + "/import", data)["create"] == count
        repeat = post(kind + "/import", data)
        assert repeat["match"] == count and repeat["create"] == 0, repeat

    catalog = [
        {"kind": "unit", "name": "pack-mm", "detail": "Pack millimetres"},
        {"kind": "vendor", "name": "Pack vendor", "detail": "Demo description"},
        {"kind": "property_group", "name": "Pack dimensions"},
        {"kind": "dictionary", "name": "Pack colors"},
        {"kind": "dictionary_value", "name": "Red", "dictionary": "Pack colors"},
        {"kind": "property", "name": "Pack length", "detail": "float",
         "group": "Pack dimensions", "unit": "pack-mm"},
        {"kind": "property", "name": "Pack color", "detail": "dictionary",
         "dictionary": "Pack colors"},
    ]
    catalog_kinds = ["unit", "vendor", "property_group", "dictionary", "dictionary_value", "property"]
    catalog_zip = archive("homestore-catalog-pack-v1", catalog_kinds,
                          "data/catalog.json", catalog, len(catalog))
    checked("catalog", catalog_zip, len(catalog))
    exported_catalog = request("/api/data-packs/catalog")
    with zipfile.ZipFile(io.BytesIO(exported_catalog)) as z:
        records = json.loads(z.read("data/catalog.json"))
        record = next(r for r in records if r["name"] == "Pack length")
        assert record["unit"] == "pack-mm" and record["group"] == "Pack dimensions", record
        assert "id" not in record and "user_id" not in record
    assert post("catalog/preview", exported_catalog)["create"] == 0

    locations = [
        {"warehouse": "Pack warehouse", "path": [], "print_title": None},
        {"warehouse": "Pack warehouse", "path": ["Shelf"], "print_title": "Pack shelf"},
        {"warehouse": "Pack warehouse", "path": ["Shelf", "Box"], "print_title": None},
        {"warehouse": None, "path": ["Pack free"], "print_title": None},
    ]
    location_zip = archive("homestore-location-pack-v1", ["warehouse", "store"],
                           "data/locations.json", locations, len(locations))
    checked("locations", location_zip, len(locations))
    exported_locations = request("/api/data-packs/locations")
    with zipfile.ZipFile(io.BytesIO(exported_locations)) as z:
        rows = json.loads(z.read("data/locations.json"))
        assert all(r in rows for r in locations), rows
    assert post("locations/preview", exported_locations)["create"] == 0

    bundle = {
        "categories": [["Bundle smoke"]],
        "catalog": [{"kind": "unit", "name": "bundle-u", "detail": "Bundle units"}],
        "locations": [{"warehouse": "Bundle warehouse", "path": [], "print_title": None}],
    }
    def bundle_zip(b):
        return archive("homestore-bundle-pack-v1",
                       [k for k in ["categories", "catalog", "locations", "category_images", "location_images"] if k in b],
                       "data/bundle.json", b, sum(len(v) for v in b.values()))
    checked("bundle", bundle_zip(bundle), 3)
    conflict = copy.deepcopy(bundle)
    conflict["categories"] = [["Must not be created"]]
    conflict["catalog"][0]["detail"] = "Incompatible unit"
    assert post("bundle/preview", bundle_zip(conflict))["conflict"] == 1
    try:
        post("bundle/import", bundle_zip(conflict))
    except urllib.error.HTTPError as e:
        assert e.code == 422, (e.code, e.read())
    else:
        raise AssertionError("Conflicting bundle imported")
    with zipfile.ZipFile(io.BytesIO(request("/api/data-packs/categories"))) as z:
        assert ["Must not be created"] not in json.loads(z.read("data/categories.json"))
    with zipfile.ZipFile(io.BytesIO(request("/api/data-packs/bundle?catalog=true"))) as z:
        assert list(json.loads(z.read("data/bundle.json"))) == ["catalog"]
    for demo, count in [("electronics", 457), ("fastener", 253), ("food", 300)]:
        data = request("/api/data-packs/demo/" + demo)
        plan = post("preview", data)
        assert plan["total"] == count, plan
    workshop = request("/api/data-packs/demo/workshop")
    with zipfile.ZipFile(io.BytesIO(workshop)) as z:
        manifest = json.loads(z.read("manifest.json"))
        assert manifest["entities"] == ["categories", "catalog", "locations"]
        assert manifest["count"] == 11
    checked("bundle", workshop, 11)
    svg = b'<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"><rect width="16" height="16" fill="blue"/></svg>'
    image = {"path": ["Pack media"], "hash": hashlib.sha256(svg).hexdigest(),
             "name": "sample.svg", "alt": "Pack icon", "data": svg.hex()}
    media_bundle = {"categories": [["Pack media"]], "category_images": [image]}
    checked("bundle", bundle_zip(media_bundle), 2)
    exported_media = request("/api/data-packs/bundle?categories=true&category_images=true")
    with zipfile.ZipFile(io.BytesIO(exported_media)) as z:
        records = json.loads(z.read("data/bundle.json"))["category_images"]
        assert image in records, records
    assert post("bundle/preview", exported_media)["conflict"] == 0
    tampered = copy.deepcopy(media_bundle)
    tampered["category_images"][0]["hash"] = "0" * 64
    conflicting = copy.deepcopy(media_bundle)
    conflicting["category_images"][0]["alt"] = "Different alt"
    assert post("bundle/preview", bundle_zip(conflicting))["conflict"] == 1
    for invalid in [tampered, conflicting]:
        try:
            post("bundle/import", bundle_zip(invalid))
        except urllib.error.HTTPError as e:
            assert e.code == 422, (e.code, e.read())
        else:
            raise AssertionError("Invalid media bundle accepted")
    assert post("bundle/preview", bundle_zip(media_bundle))["match"] == 2
    loc = [{"warehouse": "Pack media warehouse", "path": [], "print_title": None},
           {"warehouse": "Pack media warehouse", "path": ["Box"], "print_title": None}]
    loc_images = [dict(image, path=["warehouse", "Pack media warehouse"]),
                  dict(image, path=["warehouse", "Pack media warehouse", "Box"])]
    loc_bundle = {"locations": loc, "location_images": loc_images}
    checked("bundle", bundle_zip(loc_bundle), 4)
    exported_locations_media = request("/api/data-packs/bundle?locations=true&location_images=true")
    with zipfile.ZipFile(io.BytesIO(exported_locations_media)) as z:
        records = json.loads(z.read("data/bundle.json"))["location_images"]
        assert all(r in records for r in loc_images), records
    assert post("bundle/preview", exported_locations_media)["conflict"] == 0
    print("Catalog/location/bundle pack imports, conflicts, selection, media and demo previews passed.", flush=True)
