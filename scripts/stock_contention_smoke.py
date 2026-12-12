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
