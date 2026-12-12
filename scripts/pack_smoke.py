"""HTTP contract for portable category ZIP packs on either engine."""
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
