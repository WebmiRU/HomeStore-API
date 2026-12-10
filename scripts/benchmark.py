#!/usr/bin/env python3
"""Compare the same barcode GET on Go and Rust; no external dependencies."""
import argparse
import concurrent.futures
import json
import math
import os
import statistics
import time
import urllib.error
import urllib.parse
import urllib.request


def request(base, code, token):
    url = base.rstrip("/") + "/api/code/search?" + urllib.parse.urlencode({"q": code})
    headers = {"Accept": "application/json"}
    if token:
        headers["Authorization"] = "Bearer " + token
    req = urllib.request.Request(url, headers=headers)
    start = time.perf_counter_ns()
    try:
        with urllib.request.urlopen(req, timeout=15) as response:
            status = response.status
            body = response.read()
    except urllib.error.HTTPError as error:
        status = error.code
        body = error.read()
    elapsed = (time.perf_counter_ns() - start) / 1e6
    try:
        body = json.loads(body)
    except ValueError:
        body = None
    return elapsed, status, body


def signature(status, body):
    if status != 200 or not isinstance(body, dict):
        return status, None
    if body.get("blank"):
        return status, ("blank", body.get("code"), body.get("label_set"))
    hits = body["matches"] if body.get("ambiguous") else [body.get("data", body)]
    return status, sorted(
        (hit.get("type"), hit["payload"].get("id"), hit["payload"].get("title"),
         hit["payload"].get("quantity"), hit["payload"].get("store_id"))
        for hit in hits if isinstance(hit, dict) and isinstance(hit.get("payload"), dict)
    )


def measure(label, url, code, count, warmup, workers, token):
    for _ in range(warmup):
        request(url, code, token)
    started = time.perf_counter()
    if workers == 1:
        results = [request(url, code, token) for _ in range(count)]
    else:
        with concurrent.futures.ThreadPoolExecutor(max_workers=workers) as pool:
            results = list(pool.map(lambda _: request(url, code, token), range(count)))
    seconds = time.perf_counter() - started
    values = sorted(x[0] for x in results)
    statuses = sorted({x[1] for x in results})
    sig = signature(results[0][1], results[0][2])
    if statuses != [200] or any(signature(s, b) != sig for _, s, b in results):
        raise SystemExit(f"{label}: benchmark rejected: statuses={statuses}, unstable or unsuccessful result")
    if not sig[1]:
        raise SystemExit(f"{label}: no comparable result")
    p95 = values[math.ceil(0.95 * len(values)) - 1]
    print(f"{label:5s} {count:6d} requests  avg={statistics.mean(values):8.3f} ms  "
          f"p50={statistics.median(values):8.3f} ms  p95={p95:8.3f} ms  "
          f"max={values[-1]:8.3f} ms  rate={count / seconds:8.1f}/s")
    return sig


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--code", required=True, help="known barcode present in both databases")
    p.add_argument("--go", default="http://127.0.0.1:8081")
    p.add_argument("--rust", default="http://127.0.0.1:8082")
    p.add_argument("--requests", type=int, default=300)
    p.add_argument("--warmup", type=int, default=30)
    p.add_argument("--workers", type=int, default=1)
    args = p.parse_args()
    if args.requests < 1 or args.warmup < 0 or not 1 <= args.workers <= 128:
        p.error("invalid request, warmup or worker count")
    go_token = os.environ.get("HOMESTORE_GO_TOKEN")
    go_check = signature(*request(args.go, args.code, go_token)[1:])
    rust_check = signature(*request(args.rust, args.code, None)[1:])
    if go_check != rust_check or go_check[0] != 200 or not go_check[1]:
        raise SystemExit("Results differ or barcode not found; benchmark aborted")
    print("Matching scan result (type, ID, title, quantity, store); full JSON parity not asserted.")
    go = measure("Go", args.go, args.code, args.requests, args.warmup, args.workers, go_token)
    rust = measure("Rust", args.rust, args.code, args.requests, args.warmup, args.workers, None)
    if go != rust or go != go_check:
        raise SystemExit("Results changed during measurement")
    print("HTTP round-trip includes client and networking; compare release builds on same data.")


if __name__ == "__main__":
    main()
