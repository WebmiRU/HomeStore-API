"""Concurrent HTTP stock integrity regression on an isolated smoke-test database.

The caller supplies the same JSON API adapter used for its real executable.
No retries: every accepted request must be reflected in the persisted stock.
"""
from concurrent.futures import ThreadPoolExecutor
from threading import Barrier
from urllib.error import HTTPError


def exercise_stock_contention(js):
    code = "stock-contention-smoke"
    item_id = js("item", {"title": "Concurrent stock fixture", "quantity": 0,
                          "codes": [code]})["data"]["payload"]["id"]

    def balance():
        return js(f"item/{item_id}")["data"]["payload"]["quantity"]

    def journal_count():
        return js(f"item/{item_id}/movements")["meta"]["total"]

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
