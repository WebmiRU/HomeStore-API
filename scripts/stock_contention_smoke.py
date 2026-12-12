"""Concurrent HTTP stock integrity regression on an isolated smoke-test database.

The caller supplies the same JSON API adapter used for its real executable.
No retries: every accepted request must be reflected in the persisted stock.
"""
import json
from concurrent.futures import ThreadPoolExecutor
from threading import Barrier
from urllib.error import HTTPError


def parallel(call, count=8):
    barrier = Barrier(count, timeout=15)

    def worker(_):
        barrier.wait()
        try:
            return call()
        except HTTPError as exc:
            body = exc.read().decode("utf-8", errors="replace")
            if exc.code != 422:
                raise AssertionError(f"Unexpected HTTP {exc.code}: {body}") from exc
            return None

    with ThreadPoolExecutor(max_workers=count) as pool:
        return list(pool.map(worker, range(count)))


def exercise_stock_contention(js, restart=None):
    code = "stock-contention-smoke"
    item_id = js("item", {"title": "Concurrent stock fixture", "quantity": 0,
                          "codes": [code]})["data"]["payload"]["id"]

    def balance():
        return js(f"item/{item_id}")["data"]["payload"]["quantity"]

    def journal_count():
        return js(f"item/{item_id}/movements")["meta"]["total"]

    def movement(direction, quantity):
        return js("operation", {"type": "operation." + direction, "payload": [
            {"code": code, "item_id": item_id, "quantity": quantity}
        ]})["operation"]

    before = journal_count()
    incoming = parallel(lambda: movement("replenish", 1))
    assert all(op is not None for op in incoming), incoming
    assert balance() == 8, "Concurrent replenishment lost stock"
    assert journal_count() == before + 8, "Replenishment journal mismatch"

    outgoing = parallel(lambda: movement("writeoff", 3))
    accepted = [op for op in outgoing if op is not None]
    assert len(accepted) == 2, outgoing
    assert balance() == 2, "Concurrent writeoff exceeded stock"
    assert journal_count() == before + 10, "Rejected writeoff changed journal"

    op = accepted[0]
    row = op["rows"][0]["id"]
    returns = parallel(lambda: js(f"stock-operation/{op['id']}/reverse",
                                  {"rows": [{"row_id": row, "quantity": 3}]}))
    assert sum(result is not None for result in returns) == 1, returns
    assert balance() == 5, "Concurrent reversal returned stock more than once"
    assert journal_count() == before + 11, "Reversal journal mismatch"
    print("Concurrent stock smoke passed: 8 replenishments, 2/8 writeoffs, 1/8 reversals.")
    exercise_scan_identity(js)
    exercise_fractional_contention(js)
    exercise_request_replay(js, restart)
    exercise_trash_integrity(js)
    exercise_stale_card_and_label_batch(js)
    exercise_store_series(js)
    exercise_card_membership(js)
    return item_id


def exercise_scan_identity(js):
    """Distinguish a physical UUID label from a shared product barcode."""
    label = "12345678-1234-7123-8123-123456789abc"
    alias = label.replace("-", "").upper()
    second = "12345678-1234-7123-8123-123456789abd"

    def card(item_id):
        return js(f"item/{item_id}")["data"]

    def scan(code):
        return js("code/search?q=" + code)

    def rejected(call):
        try:
            call()
        except HTTPError as exc:
            body = exc.read()
            assert exc.code == 422, (exc.code, body)
        else:
            raise AssertionError("Invalid scan accepted")

    # The first spelling is deliberately uppercase and undashed.
    coded = js("item", {"title": "Physical label fixture",
                         "release_code_on_writeoff": True,
                         "codes": [alias, label, second]})["data"]
    iid = coded["payload"]["id"]
    assert coded["payload"]["quantity"] == 2, coded
    assert len(coded["codes"]) == 2, coded
    assert scan(label)["data"]["payload"]["id"] == iid
    assert scan(alias)["data"]["payload"]["id"] == iid

    # Editing with another spelling must not create a new physical unit.
    js(f"item/{iid}", {"codes": [label, second]}, "PUT")
    assert card(iid)["payload"]["quantity"] == 2

    def writeoff(code, chosen=None):
        row = {"code": code, "quantity": 1}
        if chosen is not None:
            row["item_id"] = chosen
        return js("operation", {"type": "operation.writeoff", "payload": [row]})["operation"]

    before = js(f"item/{iid}/movements")["meta"]["total"]
    op = writeoff(alias, iid)
    assert card(iid)["payload"]["quantity"] == 1
    assert scan(label)["blank"] is True
    rejected(lambda: writeoff(label, iid))
    assert card(iid)["payload"]["quantity"] == 1
    assert js(f"item/{iid}/movements")["meta"]["total"] == before + 1
    js(f"stock-operation/{op['id']}/reverse",
       {"rows": [{"row_id": op["rows"][0]["id"], "quantity": 1}]})
    assert card(iid)["payload"]["quantity"] == 2
    assert scan(alias)["data"]["payload"]["id"] == iid

    # An ordinary retail barcode may legitimately match multiple cards.
    shared = "0001234567890"
    ids = [js("item", {"title": title, "quantity": 3, "codes": [shared]})
           ["data"]["payload"]["id"] for title in ("Barcode A", "Barcode B")]
    result = scan(shared)
    assert result["ambiguous"] is True, result
    assert {m["payload"]["id"] for m in result["matches"]} == set(ids)
    rejected(lambda: writeoff(shared))
    rejected(lambda: writeoff(shared, iid))
    assert all(card(i)["payload"]["quantity"] == 3 for i in ids)
    writeoff(shared, ids[1])
    assert card(ids[0])["payload"]["quantity"] == 3
    assert card(ids[1])["payload"]["quantity"] == 2
    # A released physical label can be attached to a location by its
    # alternate spelling. Returning the previous operation must not steal it.
    op = writeoff(label, iid)
    location = js("store", {"title": "Physical label location", "code": alias})["data"]["id"]
    assert scan(label)["data"]["type"] == "store"
    assert scan(label)["data"]["payload"]["id"] == location
    js(f"store/{location}", {"code": label}, "PUT")
    assert scan(alias)["data"]["payload"]["id"] == location
    rejected(lambda: js(f"stock-operation/{op['id']}/reverse",
                        {"rows": [{"row_id": op["rows"][0]["id"], "quantity": 1}]}))
    assert card(iid)["payload"]["quantity"] == 1
    assert scan(label)["data"]["payload"]["id"] == location
    print("Scan identity smoke passed: UUID aliases, physical label release/return, ambiguous barcode, explicit selection and reassignment.")


def exercise_fractional_contention(js):
    """Check exact decimal arithmetic at stock and reversal boundaries."""
    prop = js("property", {"title": "Concurrent fractional volume", "type": "float"})["data"]["id"]
    code = "fractional-contention-smoke"
    iid = js("item", {"title": "Fractional stock fixture", "quantity": 1,
                      "codes": [code],
                      "properties": [{"property_id": prop, "values": [{"value": "1"}]}],
                      "partial_properties": [{"property_id": prop, "step": 0.1}]})["data"]["payload"]["id"]

    def current():
        item = js(f"item/{iid}")["data"]
        return item["payload"]["quantity"], item["partial"][0]["total"]

    def count():
        return js(f"item/{iid}/movements")["meta"]["total"]

    def consume(amount):
        return js("operation", {"type": "operation.writeoff", "payload": [
            {"code": code, "item_id": iid, "parts": [{"property_id": prop, "amount": amount}]}
        ]})["operation"]

    before = count()
    assert current() == (1, 1)
    results = parallel(lambda: consume("0.3"))
    accepted = [x for x in results if x is not None]
    assert len(accepted) == 3, results
    assert current() == (1, 0.1), current()
    assert count() == before + 3

    results = parallel(lambda: consume("0.1"))
    assert sum(x is not None for x in results) == 1, results
    assert current() == (0, 0), current()
    assert count() == before + 4

    op = accepted[0]
    rid = op["rows"][0]["id"]
    results = parallel(lambda: js(f"stock-operation/{op['id']}/reverse",
                                 {"rows": [{"row_id": rid, "quantity": 1, "amount": "0.1"}]}))
    assert sum(x is not None for x in results) == 3, results
    assert current() == (1, 0.3), current()
    assert count() == before + 7
    detail = js(f"stock-operation/{op['id']}")["data"]
    assert detail["rows"][0]["remaining"] == 0, detail
    print("Fractional stock contention passed: exact 0.3/0.1 writeoffs and bounded concurrent returns.")


def exercise_request_replay(js, restart=None):
    """Simulate a lost response and retry, including parallel duplicate sends."""
    code = "replay-stock-fixture"
    iid = js("item", {"title": "Replay stock fixture", "quantity": 10,
                      "codes": [code]})["data"]["payload"]["id"]

    def current():
        return js(f"item/{iid}")["data"]["payload"]["quantity"]

    def count():
        return js(f"item/{iid}/movements")["meta"]["total"]

    def rejected(call, duplicate=False):
        try:
            call()
        except HTTPError as exc:
            body = json.loads(exc.read())
            assert exc.code == 422, body
            if duplicate:
                assert "request_id" in body["errors"], body
        else:
            raise AssertionError("Unexpected successful stock replay")

    before = count()
    key = "a" * 32
    row = {"code": code, "item_id": iid, "quantity": 2}
    body = {"type": "operation.writeoff", "payload": [row], "request_id": key}
    results = parallel(lambda: js("operation", body))
    accepted = [x for x in results if x is not None]
    assert len(accepted) == 1, results
    assert current() == 8 and count() == before + 1
    rejected(lambda: js("operation", body), duplicate=True)
    rejected(lambda: js("operation", {**body, "payload": [{**row, "quantity": 1}]}), duplicate=True)
    assert current() == 8 and count() == before + 1

    # A failed transaction does not consume its identifier.
    failed = {**body, "request_id": "b" * 32, "payload": [{**row, "quantity": 99}]}
    rejected(lambda: js("operation", failed))
    js("operation", {**body, "request_id": failed["request_id"]})
    assert current() == 6 and count() == before + 2
    rejected(lambda: js("operation", {**body, "request_id": "bad-id"}))
    assert current() == 6

    op = accepted[0]["operation"]
    reverse = {"request_id": "c" * 32,
               "rows": [{"row_id": op["rows"][0]["id"], "quantity": 1}]}
    js(f"stock-operation/{op['id']}/reverse", reverse)
    rejected(lambda: js(f"stock-operation/{op['id']}/reverse", reverse), duplicate=True)
    assert current() == 7 and count() == before + 3

    correction = {"request_id": "d" * 32, "payload": [{"item_id": iid, "quantity": 9}]}
    js("operation/correction", correction)
    rejected(lambda: js("operation/correction", correction), duplicate=True)
    # A key is scoped to the actor across all three stock endpoints.
    rejected(lambda: js("operation", {**body, "request_id": correction["request_id"]}), duplicate=True)
    assert current() == 9 and count() == before + 4
    if restart is not None:
        restart()
        rejected(lambda: js("operation", body), duplicate=True)
        rejected(lambda: js("operation/correction", correction), duplicate=True)
        assert current() == 9 and count() == before + 4
    print("Stock request replay smoke passed: concurrent duplicate, failed transaction, reversal, correction, cross-route reuse and restart.")


def exercise_trash_integrity(js):
    """Preserve scanner identity, deleted descendants and historical movements."""
    label = "12345678-1234-7123-8123-123456789aff"

    def erase(kind, ident):
        js(f"{kind}/{ident}", None, "DELETE")

    def restore(kind, ident):
        return js(f"trash/{kind}/restore", {"ids": [ident]})

    def purge(kind, ident):
        return js(f"trash/{kind}/purge", {"ids": [ident]})

    def rejected(call, status=422):
        try:
            call()
        except HTTPError as exc:
            assert exc.code == status, (exc.code, exc.read())
        else:
            raise AssertionError("Unsafe trash operation accepted")

    # A formerly deleted location must not shadow a newly created item.
    location = js("store", {"title": "Trash scanner location", "code": label})["data"]["id"]
    erase("store", location)
    item = js("item", {"title": "Trash scanner item", "quantity": 3,
                       "codes": [label.replace("-", "").upper()]})["data"]["payload"]["id"]
    result = restore("store", location)
    assert result["restored"] == 0 and result["failed"], result
    assert js("code/search?q=" + label)["data"]["payload"]["id"] == item
    erase("item", item)
    assert restore("store", location)["restored"] == 1
    result = restore("item", item)
    assert result["restored"] == 0 and result["failed"], result
    assert js("code/search?q=" + label)["data"]["type"] == "store"
    erase("store", location)
    assert restore("item", item)["restored"] == 1

    # Purge cannot silently detach a recoverable item from its original shelf.
    warehouse = js("warehouse", {"title": "Trash history warehouse"})["data"]["id"]
    shelf = js("store", {"title": "Trash history shelf", "warehouse_id": warehouse})["data"]["id"]
    code = "trash-history-item"
    iid = js("item", {"title": "Trash history item", "quantity": 5,
                      "store_id": shelf, "codes": [code]})["data"]["payload"]["id"]
    op = js("operation", {"type": "operation.writeoff", "payload": [
        {"code": code, "item_id": iid, "quantity": 2}]})["operation"]
    erase("item", iid)
    assert js(f"stock-operation/{op['id']}")["data"]["rows"][0]["can_return"] is False
    erase("store", shelf)
    erase("warehouse", warehouse)
    rejected(lambda: purge("warehouse", warehouse))
    rejected(lambda: purge("store", shelf))
    assert restore("item", iid)["restored"] == 0
    assert restore("store", shelf)["restored"] == 0
    assert restore("warehouse", warehouse)["restored"] == 1
    assert restore("store", shelf)["restored"] == 1
    assert restore("item", iid)["restored"] == 1
    payload = js(f"item/{iid}")["data"]["payload"]
    assert payload["store_id"] == shelf and payload["quantity"] == 3, payload
    assert js(f"stock-operation/{op['id']}")["data"]["rows"][0]["item_id"] == iid
    assert js(f"stock-operation/{op['id']}")["data"]["rows"][0]["can_return"] is True

    # Explicit item purge preserves the immutable historical movement row.
    erase("item", iid)
    assert purge("item", iid)["purged"] == 1
    row = js(f"stock-operation/{op['id']}")["data"]["rows"][0]
    assert row["item_id"] is None and row["item_title"] == "Trash history item", row
    assert row["can_return"] is False, row
    assert row["before"] == 5 and row["after"] == 3 and row["quantity"] == 2, row
    rejected(lambda: js(f"stock-operation/{op['id']}/reverse",
                        {"rows": [{"row_id": row["id"], "quantity": 1}]}), 404)
    erase("store", shelf)
    assert purge("store", shelf)["purged"] == 1
    erase("warehouse", warehouse)
    assert purge("warehouse", warehouse)["purged"] == 1
    print("Trash integrity smoke passed: code collisions, original storage links and preserved movement history.")


def exercise_stale_card_and_label_batch(js):
    """Metadata edits must not rewind stock; bulk label links are atomic."""
    code = "stale-card-smoke"
    card = js("item", {"title": "Original card", "quantity": 5, "codes": [code]})["data"]
    iid = card["payload"]["id"]

    def current():
        return js(f"item/{iid}")["data"]

    def snapshot(row):
        return {"quantity": row["payload"]["quantity"], "codes": row["codes"],
                "release_code_on_writeoff": row["payload"].get("release_code_on_writeoff", False)}

    expected = snapshot(card)
    js("operation", {"type": "operation.writeoff", "payload": [
        {"code": code, "item_id": iid, "quantity": 2}]})
    js(f"item/{iid}", {"title": "Metadata only"}, "PUT")
    assert current()["payload"]["quantity"] == 3
    assert current()["payload"]["title"] == "Metadata only"
    before = js(f"item/{iid}/movements")["meta"]["total"]
    try:
        js(f"item/{iid}", {"quantity": 7, "expected_stock": expected}, "PUT")
    except HTTPError as exc:
        assert exc.code == 422, (exc.code, exc.read())
    else:
        raise AssertionError("Stale stock edit accepted")
    assert current()["payload"]["quantity"] == 3
    assert js(f"item/{iid}/movements")["meta"]["total"] == before
    js(f"item/{iid}", {"quantity": 7, "expected_stock": snapshot(current())}, "PUT")
    assert current()["payload"]["quantity"] == 7

    # Same stock count does not mean the labels are still identical.
    expected = snapshot(current())
    js(f"item/{iid}", {"codes": ["stale-card-replaced"]}, "PUT")
    try:
        js(f"item/{iid}", {"codes": [code], "expected_stock": expected}, "PUT")
    except HTTPError as exc:
        assert exc.code == 422, (exc.code, exc.read())
    else:
        raise AssertionError("Stale codes accepted")
    assert current()["codes"] == ["stale-card-replaced"]

    shelf = js("store", {"title": "Atomic labels shelf"})["data"]["id"]
    preset = js("label-preset")["data"][0]["id"]
    lid = js("label-list", {"title": "Atomic bulk labels", "label_preset_id": preset})["data"]["id"]
    path = f"label-list/{lid}/attach-batch"
    try:
        js(path, {"item_ids": [iid], "store_ids": [999999999]})
    except HTTPError as exc:
        assert exc.code == 404, (exc.code, exc.read())
    else:
        raise AssertionError("Invalid bulk label attachment accepted")
    result = js(f"label-list/{lid}")["data"]
    assert not result.get("items") and not result.get("stores"), result
    for _ in range(2):
        js(path, {"item_ids": [iid, iid], "store_ids": [shelf]})
        result = js(f"label-list/{lid}")["data"]
        assert [row["payload"]["id"] for row in result["items"]] == [iid]
        assert [row["id"] for row in result["stores"]] == [shelf]
    print("Stale-card and atomic label batch smoke passed.")


def exercise_store_series(js):
    """Single-store null-code regression and atomic numbered series in both databases."""
    import uuid
    def rejected(body, status=422):
        try:
            js("store/series", body)
        except HTTPError as exc:
            assert exc.code == status, (exc.code, exc.read())
        else:
            raise AssertionError(f"Invalid series accepted: {body}")

    a = js("store", {"title": "Auto-code null", "code": None})["data"]
    b = js("store", {"title": "Auto-code empty", "code": ""})["data"]
    for row in (a, b):
        assert uuid.UUID(row["code"]), row
        scan = js("code/search?q=" + row["code"])["data"]
        assert scan["type"] == "store" and scan["payload"]["id"] == row["id"], scan
    assert a["code"] != b["code"]
    custom = js("store", {"title": "Explicit code", "code": "series-explicit-code"})["data"]
    assert custom["code"] == "series-explicit-code"

    preset = next(p for p in js("label-preset")["data"] if 1 <= p["labels_per_sheet"] <= 100)
    sheet = preset["labels_per_sheet"]
    label_title = "Series smoke " + uuid.uuid4().hex[:8]
    base = {"title": "Shelf {51}", "title_print": "S-{51}", "parent_id": a["id"],
            "count": sheet * 2, "label_preset_id": preset["id"], "label_list_title": label_title}
    before = len(js("store/all")["data"])
    before_labels = len(js("label-list/all")["data"])
    rejected({**base, "title": "Shelf without counter"})
    rejected({**base, "title": "Shelf {51} {52}"})
    if sheet > 1:
        rejected({**base, "count": sheet + 1})
    # Failure after creating the label list/store must roll back both.
    rejected({**base, "images": [{"id": 999999999}]})
    assert len(js("store/all")["data"]) == before
    assert len(js("label-list/all")["data"]) == before_labels

    result = js("store/series", base)["data"]
    ids = result["store_ids"]
    assert len(ids) == sheet * 2 and len(set(ids)) == len(ids)
    assert result["label_list_id"]
    rows = [js(f"store/{sid}")["data"] for sid in ids]
    assert [r["title"] for r in rows] == [f"Shelf {i}" for i in range(51, 51 + len(ids))]
    assert [r["title_print"] for r in rows] == [f"S-{i}" for i in range(51, 51 + len(ids))]
    assert all(r["parent_id"] == a["id"] and uuid.UUID(r["code"]) for r in rows)
    assert len({r["code"] for r in rows}) == len(ids)
    linked = js(f"label-list/{result['label_list_id']}")["data"]
    assert linked["title"] == label_title and linked["label_preset_id"] == preset["id"]
    assert {r["id"] for r in linked["stores"]} == set(ids)
    assert not linked["items"] and linked["codes_count"] == 0
    before = len(js("store/all")["data"])
    rejected(base)  # duplicate set title must not create even one location
    assert len(js("store/all")["data"]) == before
    plain = js("store/series", {"title": "Drawer {0}", "count": 3})["data"]
    assert plain["label_list_id"] is None
    assert [js(f"store/{sid}")["data"]["title"] for sid in plain["store_ids"]] == ["Drawer 0", "Drawer 1", "Drawer 2"]
    print("Store series passed: generated and explicit codes, start counter, sheet multiples, inherited fields, atomic failure and linked labels.")


def exercise_card_membership(js):
    """Membership choices and transactional creation for all printable card types."""
    import uuid
    preset = js("label-preset")["data"][0]["id"]
    marker = uuid.uuid4().hex[:8]
    lists = [js("label-list", {"title": f"Membership {marker}-{i}", "label_preset_id": preset})["data"]["id"] for i in range(2)]
    def choices(kind, target=None):
        path = "label-list/choices?kind=" + kind
        if target is not None:
            path += f"&target={target}"
        return {r["id"]: r["selected"] for r in js(path)["data"]}
    for kind in ("store", "item"):
        assert not any(choices(kind).values())
        body = {"title": f"Membership {kind} {marker}", "label_list_ids": [*lists, lists[0]]}
        if kind == "item":
            body.update(quantity=1, codes=[f"membership-{marker}"])
        created = js(kind, body)["data"]
        target = created["payload"]["id"] if kind == "item" else created["id"]
        assert all(choices(kind, target)[i] for i in lists)
        js(f"label-list/{lists[0]}/{kind}/{target}", None, "DELETE")
        assert not choices(kind, target)[lists[0]] and choices(kind, target)[lists[1]]
        js(f"label-list/{lists[0]}/{kind}/{target}", {})
        assert all(choices(kind, target)[i] for i in lists)
        count = js(kind)["meta"]["total"]
        try:
            js(kind, {**body, "label_list_ids": [lists[0], 999999999]})
        except HTTPError as exc:
            assert exc.code == 404, (exc.code, exc.read())
        else:
            raise AssertionError("Creation with missing label list accepted")
        assert js(kind)["meta"]["total"] == count
    series = js("store/series", {"title": f"Membership {marker} {{1}}", "count": 2, "label_list_ids": lists})["data"]
    for sid in series["store_ids"]:
        assert all(choices("store", sid)[i] for i in lists)
    print("Card membership smoke passed: owner choices, attach/detach, duplicate selection, atomic creation and series membership.")
