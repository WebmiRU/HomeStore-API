#!/usr/bin/env python3
"""Normalize schema-only pg_dump output from the frozen, empty reference."""
from pathlib import Path
import sys

src, dst = map(Path, sys.argv[1:])
raw = src.read_text(encoding="utf-8")
# pg_dump 17+ adds psql-only protection meta commands; SQL is consumed by pgx.
lines = []
for line in raw.splitlines():
    if line.startswith(("\\restrict ", "\\unrestrict ")):
        continue
    if line.startswith("\\"):
        raise SystemExit("unexpected psql meta-command")
    if (
        line.startswith("-- Dumped ")
        or line.startswith("-- Started ")
        or line.startswith("-- Completed ")
    ):
        continue
    lines.append(line)
schema = "\n".join(lines).strip() + "\n"
for table in (
    "item",
    "store",
    '"user"',
    "stock_operation",
    "label_list",
    "audit_log",
    "thumbnail",
    "item_partial_property",
):
    if f"CREATE TABLE public.{table} (" not in schema:
        raise SystemExit(f"missing table {table}")
for name in ("russian_hunspell", "morph_root_vector", "pg_trgm"):
    if name not in schema:
        raise SystemExit(f"missing search component {name}")
dst.write_text(schema, encoding="utf-8", newline="\n")
