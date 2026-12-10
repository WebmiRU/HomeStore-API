#!/usr/bin/env python3
"""Independent semantic PDF check (CI only; not a runtime dependency)."""
import argparse
from pathlib import Path
import subprocess
import tempfile
from PIL import Image
import zxingcpp

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("pdf", type=Path)
args = parser.parse_args()
with tempfile.TemporaryDirectory() as tmp:
    prefix = Path(tmp) / "label"
    subprocess.run(
        ["pdftoppm", "-f", "1", "-l", "1", "-r", "300", "-png", str(args.pdf), str(prefix)],
        check=True,
    )
    image = Image.open(next(Path(tmp).glob("label-*.png")))
    codes = zxingcpp.read_barcodes(image)
    assert any(
        c.text == "018f0000-0000-7000-8000-000000000001"
        and c.format == zxingcpp.BarcodeFormat.DataMatrix
        for c in codes
    ), codes
    text = subprocess.check_output(["pdftotext", str(args.pdf), "-"], text=True, encoding="utf-8")
    assert "Гайка" in text and "М8" in text, text
    info = subprocess.check_output(["pdfinfo", str(args.pdf)], text=True)
    assert "A4" in info, info
    print("Independent DataMatrix decode, Cyrillic text extraction and A4 page verified.")
