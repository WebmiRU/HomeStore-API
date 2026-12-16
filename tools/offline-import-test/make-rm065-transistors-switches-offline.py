#!/usr/bin/env python3
"""Build a catalog-only offline pack of 24 items; no user photos."""
import importlib.util
import pathlib
import sys
import urllib.request
BASE = pathlib.Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location("builder", BASE / "make-homestore-offline.py")
builder = importlib.util.module_from_spec(spec)
spec.loader.exec_module(builder)
builder.ALTERNATIVES.update({
    "RM065-series.jpg": [
        "https://assets.lcsc.com/images/lcsc/900x900/20230125_BOCHEN-Chengdu-Guosheng-Tech-RM065-103-10K_C5205021_front.jpg"
    ],
    "RM065-series-datasheet.pdf": [
        "https://atta.szlcsc.com/upload/public/pdf/source/20221019/6263C46FBC7F1B66CBAADA74DC5EFAA2.pdf",
        "https://www.hestore.eu/en/prod_getfile.php?id=11519"
    ],
    "BC337-catalog.jpg": [
        "https://www.taydaelectronics.com/media/catalog/product/cache/f10e689d0ba58569acb0fbc581fd6b74/T/O/TO-92_233.jpg"
    ],
    "BC327-catalog.jpg": [
        "https://www.taydaelectronics.com/media/catalog/product/cache/f10e689d0ba58569acb0fbc581fd6b74/T/O/TO-92_233.jpg"
    ],
    "2N2222-catalog.jpg": [
        "https://aragonelectronica.com/cdn/shop/products/imagen_2023-02-20_112153344.png?v=1676913715&width=1445"
    ],
    "2N2907-catalog.jpg": [
        "https://mm.digikey.com/Volume0/opasdata/d220001/derivates/1/003/243/006/MFG_4878~TO92-FORMED~~3_sml%28200x200%29.jpg"
    ],
    "2N2222-reference.pdf": [
        "https://www.hshybb.com/pdf/2N2222.pdf"
    ],
    "2SA1015-reference.pdf": [
        "https://www.taydaelectronics.com/datasheets/files/A-146.PDF"
    ],
    "2SC1815-reference.pdf": [
        "https://www.romstore.ru/system/storage/download/2SC1815UTC.PDF",
        "https://www.taydaelectronics.com/datasheets/A-152.pdf"
    ],
    "S8050-reference.pdf": [
        "https://atta.szlcsc.com/upload/public/pdf/source/20241219/45026699DAD28B0CA116024B111A9E19.pdf"
    ],
    "S8550-reference.pdf": [
        "https://datasheet.lcsc.com/datasheet/pdf/bc89a4d98b1d448f8f12e4f8e264caf4.pdf?productCode=C141644"
    ],
    "Kailh-CMI1266-reference.pdf": [
        "https://atta.szlcsc.com/upload/public/pdf/source/20190626/C400257_E77EDC0EB6AA107463437A33859708E0.pdf",
        "https://atta.szlcsc.com/upload/public/pdf/source/20190626/C400257_E77EDC0EB6AA107463437A33859708E0.pdf?Expires=4070880000&OSSAccessKeyId=LTAIJDIkh7KmGS1H&Signature=3y4Kpd%2Fxopuggd%2Fof4rTtDMCr1g%3D&response-content-disposition=attachment%3Bfilename%3DC400257_%25E8%25A1%258C%25E7%25A8%258B%25E5%25BC%2580%25E5%2585%25B3_CMI126603D09_%25E8%25A7%2584%25E6%25A0%25BC%25E4%25B9%25A6_WJ170343.PDF",
        "https://p.globalsources.com/IMAGES/PDT/SPEC/343/K1161336343.pdf",
        "https://www.kailh.com/pdf/CMI126603D09.pdf",
        "http://www.kailh.com/pdf/CMI126603D09.pdf"
    ],
    "MTS-series-datasheet.pdf": [
        "https://www.danomsk.ru/upload/iblock/45b/103942_bfd87bf2dbf37b0097b893377ca0118d.pdf",
        "https://www.fabian.com.mt/viewer/45977/pdf.pdf"
    ]
})
OriginalRequest = urllib.request.Request
def request(*args, **kwargs):
    headers = kwargs.get("headers")
    if headers and headers.get("User-Agent") == "HomeStore-OfflinePack/1.0":
        kwargs["headers"] = dict(headers, **{"User-Agent": "Mozilla/5.0"})
    return OriginalRequest(*args, **kwargs)
def main():
    source = BASE / "HomeStore-rm065-transistors-switches-24-source.zip"
    output = BASE / "HomeStore-rm065-transistors-switches-24-offline.zip"
    if not source.is_file():
        raise SystemExit("Missing source archive: " + str(source))
    urllib.request.Request = request
    sys.argv = [str(BASE / "make-homestore-offline.py"), str(source), "--output", str(output)]
    try:
        return builder.main()
    finally:
        urllib.request.Request = OriginalRequest
if __name__ == "__main__":
    sys.exit(main())
