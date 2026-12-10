#!/usr/bin/env python3
"""Round-trip backup on the isolated, synthetic CI PostgreSQL instance only."""
import io
import json
import sys
import urllib.error
import urllib.request
import zipfile


def main():
    origin = sys.argv[1]
    if origin != "http://127.0.0.1:18081":
        raise SystemExit("fixture-only test")
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    token = "parity-owner-a"

    def request(path, body=None, method="GET", content_type="application/json"):
        req = urllib.request.Request(
            origin + "/api/system/" + path,
            data=body,
            method=method,
            headers={"Authorization": "Bearer " + token, "Content-Type": content_type},
        )
        with opener.open(req, timeout=60) as response:
            return response.read()

    settings = json.loads(request("settings"))
    assert settings["active_driver"] == "postgres"
    assert settings["config"]["database"]["postgres"]["database"] == "homestore_go"
    options = {
        "include_images": False,
        "include_config": True,
        "include_db_credentials": False,
        "include_s3_credentials": False,
    }
    result = json.loads(request("backups", json.dumps(options).encode(), "POST"))
    archive = request("backups/" + result["name"])
    with zipfile.ZipFile(io.BytesIO(archive)) as z:
        assert json.loads(z.read("manifest.json"))["dialect"] == "postgres"
        assert json.loads(z.read("config.json"))["database"]["postgres"]["password"] == ""
        assert json.loads(z.read("data/item.json"))["rows"]
    result = json.loads(
        request("backups/restore?confirm=replace", archive, "POST", "application/zip")
    )
    assert result["data_restored"] and result["config_saved"]
    try:
        request("access")
    except urllib.error.HTTPError as error:
        assert error.code == 401
    else:
        raise AssertionError("PostgreSQL session survived restore")
    print("PostgreSQL fixture logical backup/restore passed")


if __name__ == "__main__":
    main()
