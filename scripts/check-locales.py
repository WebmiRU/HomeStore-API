#!/usr/bin/env python3
"""Check external locale parity and statically referenced translation keys."""
import json
from pathlib import Path
import re
import sys

ROOT = Path(__file__).resolve().parents[1]
FRONT = ROOT / "frontend"
PLURALS = ("one", "few", "many")


def unique_object(pairs):
    out = {}
    for key, value in pairs:
        if key in out:
            raise ValueError(f"Duplicate translation key: {key}")
        out[key] = value
    return out


def placeholders(value):
    return set(re.findall(r"\{(\w+)\}", value))


def main():
    errors = []
    dictionaries = {}
    for code in ("ru", "en"):
        path = FRONT / "public/locales" / (code + ".json")
        d = json.loads(path.read_text(encoding="utf-8"), object_pairs_hook=unique_object)
        if not isinstance(d, dict) or not d:
            raise ValueError(f"Invalid dictionary: {path}")
        for key, value in d.items():
            if not isinstance(value, str) or not value.strip():
                errors.append(f"{code}: invalid/empty value for {key}")
        dictionaries[code] = d
    ru, en = dictionaries["ru"], dictionaries["en"]
    for key in sorted(ru.keys() ^ en.keys()):
        errors.append(f"Missing locale key: {key}")
    for key in sorted(ru.keys() & en.keys()):
        if isinstance(ru[key], str) and isinstance(en[key], str):
            if placeholders(ru[key]) != placeholders(en[key]):
                errors.append(f"Placeholder mismatch: {key}")
    expected = set(ru) - {"_name"}
    key_type = FRONT / "app/i18n/ru.ts"
    declared = set(re.findall(r'^\s*\|\s*"([^"]+)"', key_type.read_text(encoding="utf-8"), re.M))
    for key in sorted(expected ^ declared):
        errors.append(f"TypeScript translation key out of sync: {key}")
    # Restrict to literal dotted translation identifiers. Dynamic keys are
    # outside this static analysis and require browser acceptance tests.
    pattern = re.compile(r"""\b(t|tp)\(\s*(['"])([\w-]+(?:\.[\w-]+)+)\2""")
    for path in sorted((FRONT / "app").rglob("*")):
        if path.suffix not in {".vue", ".ts"}:
            continue
        for match in pattern.finditer(path.read_text(encoding="utf-8")):
            function, _, key = match.groups()
            # Concatenated keys are dynamic; check known finite sets below.
            if re.match(r"\s*\+", path.read_text(encoding="utf-8")[match.end():]):
                continue
            needed = [key] if function == "t" else [f"{key}.{p}" for p in PLURALS]
            for k in needed:
                if k not in expected:
                    errors.append(f"{path.relative_to(ROOT)}: missing {k}")
    for suffix in ("queued", "running", "cancelling", "cancelled", "completed", "failed", "interrupted"):
        if "system.backup_job_" + suffix not in expected:
            errors.append(f"Missing backup status: {suffix}")
    for suffix in ("prepare", "database", "images", "config", "archive", "publish"):
        if "system.backup_stage_" + suffix not in expected:
            errors.append(f"Missing backup stage: {suffix}")
    setup = FRONT / "public/setup.html"
    for key in re.findall(r'data-t="([^"]+)"', setup.read_text(encoding="utf-8")):
        if "setup." + key not in expected:
            errors.append(f"setup.html: missing setup.{key}")
    if errors:
        print("\n".join(sorted(set(errors))))
        return 1
    print(f"Locale audit passed: {len(expected)} matching typed translation keys, placeholders and literal references.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
