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
    return item_id
