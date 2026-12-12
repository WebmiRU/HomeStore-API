"""Authenticated API permission regression against a disposable executable."""
from urllib.error import HTTPError


def exercise_access_permissions(request, admin):
    def call(token, path, data=None, method=None):
        return request(path, data, token=token, method=method)

    def rejected(token, path, data=None, method=None, statuses=(403,)):
        try:
            call(token, path, data, method)
        except HTTPError as exc:
            body = exc.read()
            assert exc.code in statuses, (path, exc.code, body)
        else:
            raise AssertionError(f"Unauthorized request accepted: {method} {path}")

    credentials = {"email": "access-smoke@example.test", "password": "access-smoke-password"}
    uid = call(admin, "user", {"name": "Access smoke", **credentials})["data"]["id"]
    guest = request("login", credentials)["token"]

    def create(kind, data):
        return call(admin, kind, data)["data"]

    def grant(warehouse, rights):
        return create("access", {"warehouse_id": warehouse, "user_id": uid, "rights": rights})["id"]

    def rights(ident, values):
        call(admin, f"access/{ident}", {"rights": values}, "PUT")

    def get(ident):
        return call(admin, f"item/{ident}")["data"]

    source = create("warehouse", {"title": "Access source"})["id"]
    dest = create("warehouse", {"title": "Access destination"})["id"]
    a = create("store", {"title": "Access source shelf", "warehouse_id": source})["id"]
    b = create("store", {"title": "Access destination shelf", "warehouse_id": dest})["id"]
    code = "access-smoke-label-one"
    coded = create("item", {"title": "Coded source", "store_id": a, "codes": [code],
                           "release_code_on_writeoff": True})["payload"]["id"]
    ordinary = create("item", {"title": "Ordinary source", "store_id": a, "quantity": 5,
                               "codes": ["access-smoke-ordinary"]})["payload"]["id"]
    private = call(guest, "item", {"title": "Guest private", "quantity": 4,
                                  "codes": ["access-smoke-private"]})["data"]["payload"]["id"]

    rejected(guest, f"item/{ordinary}", statuses=(404,))
    rejected(admin, f"item/{private}", statuses=(404,))
    rejected(guest, "system/settings")
    rejected(guest, "system/backups")
    src_grant = grant(source, ["view", "move", "modify", "correct", "catalog", "writeoff"])
    dst_grant = grant(dest, ["view", "move", "catalog"])
    assert call(guest, f"item/{coded}")["data"]["payload"]["id"] == coded

    # Move alone is allowed; combined metadata/catalog updates cannot bypass
    # the destination's permissions.
    path = f"item/{coded}"
    combined = {"store_id": b, "title": "Unauthorized title"}
    rejected(guest, path, combined, "PUT")
    assert get(coded)["payload"]["store_id"] == a
    assert get(coded)["payload"]["title"] == "Coded source"
    rejected(guest, f"item/{ordinary}", {"store_id": b, "category_id": None}, "PUT")
    assert get(ordinary)["payload"]["store_id"] == a

    # A coded-card edit changes physical stock, even without a quantity field.
    rights(dst_grant, ["view", "move", "modify", "catalog"])
    combined = {"store_id": b, "codes": [code, "access-smoke-label-two"]}
    rejected(guest, path, combined, "PUT")
    assert get(coded)["payload"]["store_id"] == a
    assert get(coded)["payload"]["quantity"] == 1
    rights(dst_grant, ["view", "move", "modify", "catalog", "correct"])
    call(guest, path, combined, "PUT")
    assert get(coded)["payload"]["store_id"] == b
    assert get(coded)["payload"]["quantity"] == 2

    # A mixed-owner batch must be entirely rejected, not partially applied.
    batch = {"type": "operation.writeoff", "payload": [
        {"code": "access-smoke-ordinary", "item_id": ordinary, "quantity": 1},
        {"code": "access-smoke-private", "item_id": private, "quantity": 1}]}
    rejected(guest, "operation", batch, statuses=(422,))
    assert get(ordinary)["payload"]["quantity"] == 5
    assert call(guest, f"item/{private}")["data"]["payload"]["quantity"] == 4

    # An already-open browser still has the same token after the grant is
    # revoked; the server must check permissions again on every mutation/read.
    call(admin, f"access/{src_grant}", None, "DELETE")
    rejected(guest, f"item/{ordinary}", statuses=(404,))
    rejected(guest, "code/search?q=access-smoke-ordinary", statuses=(404,))
    rejected(guest, "operation", {"type": "operation.writeoff", "payload": [
        {"code": "access-smoke-ordinary", "item_id": ordinary, "quantity": 1}]},
        statuses=(403, 404, 422))
    rejected(guest, f"item/{ordinary}", {"title": "Stale edit"}, "PUT", statuses=(403, 404))
    assert get(ordinary)["payload"]["quantity"] == 5
    assert get(ordinary)["payload"]["title"] == "Ordinary source"
    assert call(guest, f"item/{coded}")["data"]["payload"]["id"] == coded
    # The scanner pinned the original ID before revocation. A now-visible
    # replacement with the same barcode must not receive the stale writeoff.
    replacement = call(guest, "item", {"title": "Replacement after revocation", "quantity": 3,
                                       "codes": ["access-smoke-ordinary"]})["data"]["payload"]["id"]
    assert call(guest, "code/search?q=access-smoke-ordinary")["data"]["payload"]["id"] == replacement
    rejected(guest, "operation", {"type": "operation.writeoff", "payload": [
        {"code": "access-smoke-ordinary", "item_id": ordinary, "quantity": 1}]}, statuses=(422,))
    assert call(guest, f"item/{replacement}")["data"]["payload"]["quantity"] == 3
    assert get(ordinary)["payload"]["quantity"] == 5

    call(admin, f"user/{uid}/blocked", {"blocked": True}, "PUT")
    rejected(guest, f"item/{private}", statuses=(401,))
    rejected(guest, f"item/{coded}", statuses=(401,))
    call(admin, f"user/{uid}/blocked", {"blocked": False}, "PUT")
    rejected(guest, f"item/{private}", statuses=(401,))
    fresh = request("login", credentials)["token"]
    assert call(fresh, f"item/{private}")["data"]["payload"]["id"] == private
    call(fresh, "logout", {}, "POST")
    rejected(fresh, f"item/{private}", statuses=(401,))
    print("Authenticated permission smoke passed: isolation, destination rights, atomic mixed-owner batch, revocation, blocking and logout.")
