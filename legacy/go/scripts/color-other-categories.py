#!/usr/bin/env python3
"""Color the existing electronics and fastener SVGs, preserving their geometry."""
from pathlib import Path
import re
import xml.etree.ElementTree as ET

ROOT = Path(__file__).resolve().parents[1] / "demo_data"
EXPECTED = {"electronics": 457, "fastener": 253}
OUTLINE = "#293d4b"
STEEL = "#a9bfce"
SILVER = "#d5e0e7"
SHADOW = "#829dad"
GOLD = "#dfb15d"
COPPER = "#d69a72"
BOARD = "#86ba8b"
DARK = "#91a4b7"

# Broad category palettes are refined below for recurring component templates.
ELECTRONICS = {
    "Акустические": ("#a9bace", "#d9e3eb", "#849db7"),
    "Датчики": ("#83c3c4", "#c5e1e2", "#e7b66c"),
    "Инструменты": ("#75b6d7", "#d1dce4", "#e9ab5a"),
    "Конструкционные": ("#b1c8d7", "#dbe6ea", "#d5ad76"),
    "Материалы для пайки": ("#75b6d7", "#d8e1e5", "#dcaa65"),
    "Микросхемы": ("#97a9bb", "#d2dee7", GOLD),
    "Оптоэлектроника": ("#ed9a76", "#bbddec", "#81bd91"),
    "Пассивные": ("#e5bf83", "#d0e0e9", "#8ab8d4"),
    "Платы": (BOARD, "#c8dfca", GOLD),
    "Полупроводниковые": (DARK, SILVER, GOLD),
    "Провода": ("#84b3db", "#c7daea", COPPER),
    "Разъёмы": ("#83b5cb", "#d6e0e6", GOLD),
    "Электромеханические": ("#8db8ce", "#d1dfe8", "#dbaf73"),
    "Электронные модули": (BOARD, "#9cbdd4", GOLD),
    "Электропитание": ("#80afd0", "#d8e2e8", "#e5aa66"),
}
FASTENERS = {
    "Анкеры": ("#b9c9d4", "#e3ebee", "#91a9b9"),
    "Болты": ("#9db9ca", "#d4e1e8", "#7895a9"),
    "Винты": ("#a5bacd", "#dae4ea", "#819aaf"),
    "Гайки": ("#a5bbc9", "#d6e2e9", "#819bab"),
    "Гвозди": ("#9db6c7", "#d9e5eb", "#819bad"),
    "Заклёпки": ("#b3c4ce", "#e0e8ec", "#8fa7b7"),
    "Мебельный": ("#dbbb82", "#f0d7a7", "#b99a61"),
    "Монтажный": ("#9eb8c9", "#d8e4ea", "#809eb1"),
    "Пружины": ("#8ea9bc", "#cbdce6", "#7490a4"),
    "Резьбовые": ("#d5af6a", "#ebd19a", "#b78f4f"),
    "Саморезы": ("#9aafbf", "#d1dce5", "#728c9e"),
    "Стопорные": ("#91aabd", "#d2e0e8", "#7894a7"),
    "Такелаж": ("#9cb6c5", "#d7e3e9", "#7994a7"),
    "Шайбы": ("#aec4d2", "#dfe8ed", "#879fb0"),
    "Шпильки": ("#9ab5c7", "#d3dfe7", "#7894a6"),
    "Шпонки": ("#a1bbcb", "#dce6eb", "#839bac"),
    "Штифты": ("#a2bccd", "#d6e4ec", "#809daf"),
}
TAGS = re.compile(r"<(?:g|path|ellipse|rect|circle|polygon|polyline|line)\b[^>]*>")
ATTR = re.compile(r'([\w:-]+)="([^"]*)"')
COLORED = re.compile(r'(?:fill|stroke)="#[0-9a-fA-F]{6}"')


def geometry(source):
    return [
        (e.tag, {k: v for k, v in e.attrib.items() if k not in ("fill", "stroke")}, e.text)
        for e in ET.fromstring(source).iter()
    ]


def group_palette(path, table, default):
    name = path.parts[4] if len(path.parts) > 4 else ""
    return next((v for k, v in table.items() if name.startswith(k)), default)


def number(attrs, key):
    try:
        return float(attrs.get(key, 0))
    except ValueError:
        return 0


def recolor(source, path, catalog):
    if COLORED.search(source):
        return source
    rel = path.relative_to(ROOT.parent)
    name = path.stem.lower()
    context = str(rel).lower()
    is_electronics = catalog == "electronics"
    if is_electronics:
        body, light, accent = group_palette(rel, ELECTRONICS, (BOARD, SILVER, GOLD))
    else:
        body, light, accent = group_palette(rel, FASTENERS, (STEEL, SILVER, SHADOW))
        if any(s in name for s in ("латун", "бронз", "вплавляем")):
            body, light, accent = "#d6ae65", "#f0d59e", "#b78b49"
        elif any(s in name for s in ("медн", "медь")):
            body, light, accent = COPPER, "#f0c1a0", "#b97950"
        elif any(s in name for s in ("пластик", "нейлон", "полимер", "дюбел")) and "гвозд" not in name:
            body, light, accent = "#83b8d5", "#c6e1eb", "#6097b8"
        elif any(s in name for s in ("чёрн", "черн", "оксидир", "ворон")):
            body, light, accent = "#8498aa", "#b8c7d1", "#617b8e"
        elif "оцинк" in name:
            body, light, accent = "#bed0c4", "#e1e9de", "#95b2a1"
        elif "резин" in name:
            body, light, accent = "#91a2ae", "#bdccd4", "#6f8796"

    fills = 0
    count = 0
    # All text/path labels outside the original drawing group remain untouched.
    # Preserve the white background and true black markings.
    def replace(match):
        nonlocal fills, count
        tag = match.group()
        kind = tag.split()[0].lstrip("<")
        a = dict(ATTR.findall(tag))
        if a.get("width") == "240" and a.get("height") == "240":
            return tag
        if a.get("stroke") == "white" and is_electronics:
            return tag.replace('stroke="white"', f'stroke="{body}"')
        if a.get("stroke") == "black":
            tag = tag.replace('stroke="black"', f'stroke="{OUTLINE}"')
        # Resistor bands: exact template and position; do not color text.
        if is_electronics and kind == "rect" and a.get("y") == "62" and a.get("width") == "7" and a.get("height") == "36":
            bands = {"49": "#c87c43", "64": "#34444d", "80": "#db775d", "107": GOLD}
            if a.get("x") in bands:
                fills += 1
                return re.sub(r'fill="(?:white|black)"', f'fill="{bands[a["x"]]}"', tag)
        if a.get("fill") != "white":
            return tag
        w, h = number(a, "width"), number(a, "height")
        rx, ry = number(a, "rx"), number(a, "ry")
        d = a.get("d", "")
        color = body
        if is_electronics:
            if kind == "rect" and a.get("x") == "13" and a.get("y") == "23" and w == 134 and h == 114:
                color = BOARD
            elif kind == "circle" and number(a, "r") <= 4:
                # Small mounting holes on board corners are white, pads gold.
                if (a.get("cx"), a.get("cy")) in {("22", "32"), ("138", "32"), ("22", "128"), ("138", "128")}:
                    return tag
                color = GOLD
            elif kind == "rect" and ((w <= 12 and h >= 18) or (h <= 12 and w >= 18)):
                color = SILVER
            elif d.startswith("M48 99V54Q48 19"):
                color = next((v for k, v in (("зел", "#75bd89"), ("син", "#83b9e8"), ("жёл", "#f0cd68"), ("жел", "#f0cd68"), ("бел", "#e4eef0"), ("ультрафиол", "#bb9cd9")) if k in name), "#e58b79")
            elif d.startswith("M32 80Q32 61"):
                color = "#e9ca91"
            elif d.startswith("M17 72H36"):
                color = SILVER
            elif kind == "rect" and w == 24 and h == 36 and a.get("x") == "58":
                color = "#a9c1d0"
            elif kind == "rect" and w == 63 and h == 54 and a.get("x") == "82":
                color = "#7eb7d5"
            elif kind == "rect" and w in (55, 50) and h in (49, 53) and a.get("x") in ("42", "54"):
                color = DARK
            elif kind == "ellipse":
                color = light if ry < rx * 0.6 else body
            elif kind == "rect" and w >= 45 and h >= 30:
                color = body if count % 3 != 1 else light
            elif kind == "rect" and w <= 35 and h <= 35:
                color = accent if count % 3 == 0 else light
            elif kind == "circle":
                color = light if count % 2 else accent
            else:
                color = body if count % 3 != 2 else light
        else:
            if kind == "ellipse" and a.get("cx") == "120" and rx <= 36 and ("шайб" in context or "гайк" in context):
                # The central washer/nut bore is a white opening.
                return tag
            elif kind == "ellipse":
                color = light
            elif kind == "polygon":
                color = light
            elif kind == "rect":
                color = accent if h < 15 else body
            elif kind == "path":
                # Head/top surfaces versus side and body; retain consistent material.
                color = light if count % 3 == 1 else body
                if d.startswith("M58 83V126"):
                    color = accent
        count += 1
        fills += 1
        return tag.replace('fill="white"', f'fill="{color}"')

    result = TAGS.sub(replace, source)
    if fills == 0:
        # Drawings consisting only of strokes (e.g. coil springs) need
        # a colored outline, not invented filled regions.
        result = result.replace(f'stroke="{OUTLINE}"', f'stroke="{accent if is_electronics else body}"', 1)
    return result


def main():
    for catalog, expected in EXPECTED.items():
        files = sorted((ROOT / catalog / "SVG").rglob("*.svg"))
        if len(files) != expected:
            raise RuntimeError(f"{catalog}: expected {expected}, found {len(files)}")
        changed = 0
        for path in files:
            source = path.read_text(encoding="utf-8")
            result = recolor(source, path, catalog)
            if geometry(source) != geometry(result):
                raise ValueError(f"Geometry changed: {path}")
            if '<rect width="240" height="240" fill="white"/>' not in result:
                raise ValueError(f"Background changed: {path}")
            if not COLORED.search(result):
                raise ValueError(f"No color: {path}")
            if recolor(result, path, catalog) != result:
                raise ValueError(f"Not idempotent: {path}")
            if result != source:
                path.write_text(result, encoding="utf-8")
                changed += 1
        print(f"{catalog}: checked {len(files)} SVGs, changed {changed}")


if __name__ == "__main__":
    main()
