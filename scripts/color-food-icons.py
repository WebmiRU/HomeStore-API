#!/usr/bin/env python3
"""Color the existing food icon templates without changing geometry."""
from pathlib import Path
import re
import xml.etree.ElementTree as ET

ROOT = Path(__file__).resolve().parents[1] / "demo_data/food/SVG/Продукты питания"
# Package, label, food, secondary color, cap.
PALETTES = [
    ("Консервы", "#59bfd0", "#e7f2ef", "#d78e72", "#82ad67", "#c5d3d9"),
    ("Крупы", "#e99e54", "#fff0cb", "#d9ad54", "#96ad64", "#b6874e"),
    ("Макаронные", "#df9f45", "#fff2ca", "#edbc56", "#db9d3e", "#c77348"),
    ("Масла", "#f7cf62", "#fff2cb", "#e4a637", "#83a65a", "#6ba66a"),
    ("Молочные", "#9ccde7", "#f7fbff", "#fff1cf", "#a9d8d1", "#659abf"),
    ("Мука", "#ef9a48", "#fff0c7", "#eab344", "#d5ad76", "#ae835b"),
    ("Напитки", "#71bfda", "#e7f5fa", "#63b0c9", "#8dbb75", "#5296b4"),
    ("Орехи", "#c99a67", "#f8e9ca", "#bd8754", "#e4b575", "#8d654c"),
    ("Сахар", "#a9c8dc", "#f7fafb", "#f3ede0", "#c5dce7", "#78a5bd"),
    ("Сладости", "#d893ac", "#fae7e5", "#ad7355", "#e5aa66", "#b87794"),
    ("Соусы", "#e68b69", "#fff1d2", "#db654d", "#8fb26b", "#8eaa6b"),
    ("Специализированное", "#8db6cd", "#e8f1f3", "#e4bc83", "#82af86", "#6695b3"),
    ("Специи", "#e3b46b", "#fff0d0", "#b98757", "#86ad65", "#9d7954"),
    ("Сухие завтраки", "#e6b467", "#fff0cd", "#d9a95d", "#8eb36b", "#bb8954"),
    ("Сухие закуски", "#e9a85b", "#fff1cc", "#e8b65f", "#d49a4e", "#b97849"),
]
BODY = (
    "M28 34V132",
    "M13 57Q13 35",
    "M33 14H127",
    "M62 15H98",
    "M41 25V38",
    "M33 44L54",
    "M49 32Q39",
    "M28 37V132",
    "M25 30L106",
)
OUTLINE = "#293d4b"


def palette(path):
    parts = path.relative_to(ROOT).parts
    body, label, food, accent, lid = next(p[1:] for p in PALETTES if parts[0].startswith(p[0]))
    name = "/".join(parts).lower()
    for words, colors in (
        (
            ("рыбн", "сардин", "тунец", "шпрот", "скумбр"),
            ("#59bfd0", "#e7f2ef", "#83a9bf", "#b4d7db", "#c5d3d9"),
        ),
        (
            ("томат", "кетчуп", "паприка", "красный острый"),
            ("#e46f53", "#fff1d2", "#d94e39", "#77a55c", "#6ba66a"),
        ),
        (
            ("олив", "зелень", "травы", "базилик", "укроп", "петруш", "орегано"),
            ("#9db875", "#f0f3db", "#72964d", "#b2cb78", "#678b54"),
        ),
        (
            ("кофе", "какао", "шоколад", "корица"),
            ("#b58a67", "#f4e3cd", "#926446", "#c69a72", "#825940"),
        ),
        (
            ("ягод", "варенье", "джем", "чернослив"),
            ("#d893ac", "#f9e4ed", "#b95e82", "#e5a0ad", "#a16b91"),
        ),
        (
            ("мёд", "горчиц", "куркум", "карри"),
            ("#e9b34d", "#fff2cb", "#e3a334", "#d48835", "#a5804b"),
        ),
        (
            ("вода питьевая", "газированная"),
            ("#9dd6e8", "#eff9fc", "#c7eaf4", "#75bad6", "#5798bb"),
        ),
    ):
        if any(word in name for word in words):
            body, label, food, accent, lid = colors
            break
    return body, label, food, accent, lid


def colorize(original, path):
    body, label, food, accent, lid = palette(path)
    count = 0

    def shape(match):
        nonlocal count
        tag = match.group()
        if 'fill="white"' not in tag:
            # Thin open strokes form strands of long pasta.
            if "Макаронные" in str(path) and 'stroke-width="3"' in tag:
                return tag.replace('stroke-width="3"', 'stroke-width="3" stroke="#d19a3e"')
            return tag
        if 'width="240" height="240"' in tag:
            return tag
        d = re.search(r' d="([^"]+)"', tag)
        d = d.group(1) if d else ""
        if d.startswith(BODY):
            color = body
        elif d.startswith("M41 47Q80 40"):
            color = label
        elif d.startswith("M50 86 Q10 62") or d.startswith("M50 14V30"):
            color = "#82ad67"
        elif d.startswith("M12 52Q34 16"):
            color = "#b4d7db"
        elif d.startswith("M50 27C17 8"):
            color = "#e16b53"
        elif tag.startswith("<rect") and any(
            x in tag for x in ('y="9"', 'y="12"', 'y="17"', 'y="25"')
        ):
            color = lid
        elif tag.startswith("<ellipse") and any(
            x in tag
            for x in ('cy="34" rx="52"', 'cy="34" rx="46"', 'cy="33" rx="12"', 'cy="44" rx="12"')
        ):
            color = "#c5d3d9"
        elif tag.startswith("<ellipse") and ('rx="5" ry="2"' in tag or 'rx="6" ry="2.7"' in tag):
            color = "#829aa7"
        elif d.startswith("M12 31L52 9"):
            color = "#f4f0e5" if "тростников" not in str(path).lower() else "#c28d56"
        else:
            color = food if count % 4 != 3 else accent
        count += 1
        return tag.replace('fill="white"', f'fill="{color}"')

    colored = re.sub(r"<(?:path|ellipse|rect|circle|polygon)\b[^>]*>", shape, original)
    if not re.search(r'(?:fill|stroke)="#[0-9a-f]{6}"', colored):
        # Line-only icons retain their exact geometry and get a product-color stroke.
        return colored.replace('stroke="black"', f'stroke="{food}"', 1)
    return colored.replace('stroke="black"', f'stroke="{OUTLINE}"', 1)


def geometry(svg):
    tree = ET.fromstring(svg)
    return [
        (e.tag, {k: v for k, v in e.attrib.items() if k not in ("fill", "stroke")}, e.text)
        for e in tree.iter()
    ]


def main():
    changed = 0
    files = sorted(ROOT.rglob("*.svg"))
    assert len(files) == 299, len(files)
    for path in files:
        source = path.read_text(encoding="utf-8")
        result = colorize(source, path)
        assert geometry(source) == geometry(result), path
        assert '<rect width="240" height="240" fill="white"/>' in result, path
        assert result != source or re.search(r'(?:fill|stroke)="#[0-9a-f]{6}"', result), path
        if source != result:
            path.write_text(result, encoding="utf-8")
            changed += 1
    print(f"Checked {len(files)} food SVGs; changed {changed}")


if __name__ == "__main__":
    main()
