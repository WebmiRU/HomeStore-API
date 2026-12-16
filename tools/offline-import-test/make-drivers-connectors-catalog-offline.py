#!/usr/bin/env python3
"""Build the combined six-card catalog-only offline archive."""
import importlib.util
import pathlib
import sys
import urllib.request

BASE = pathlib.Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location("builder", BASE / "make-homestore-offline.py")
builder = importlib.util.module_from_spec(spec)
spec.loader.exec_module(builder)
builder.ALTERNATIVES.update({
    "A4988-red-green.jpg": ["https://ardufocus.com/assets/images/pages/a4988-board-example.png", "https://static.wixstatic.com/media/c8d103_2b3d991ba3fe470ab19e76ec9cff5d56~mv2.png/v1/fill/w_800%2Ch_800%2Cal_c%2Cq_90%2Cenc_auto/c8d103_2b3d991ba3fe470ab19e76ec9cff5d56~mv2.png"],
    "A4988-red.jpg": ["https://www.direnc.net/a4988-step-motor-surucu-devresi-surucu-ve-kontrol-kartlari-biqu-36712-52-B.jpg"],
    "DRV8825-datasheet.pdf": ["https://www.pololu.com/file/0J590/drv8825.pdf"],
    "DRV8825-module-manual.pdf": ["https://www.joy-it.net/files/files/Produkte/SBC-MD-DRV8825/SBC-MD-DRV8825_Manual-EN.pdf"],
    "GX12-4-reference.pdf": ["https://www.renhotecpro.com/wp-content/uploads/2022/01/GX-Series-Aviation-Connectors-Presentation-1.pdf"],
    "RCA-plugs-catalog.jpg": ["https://i.ebayimg.com/images/g/tqwAAMXQ0pNRxu0q/s-l1200.jpg"],
    "RCA-gold-catalog.jpg": ["https://i.ebayimg.com/images/g/Q24AAOSwS7hXAOSu/s-l1200.jpg"],
    "RCA-gold-reference.pdf": ["https://www.cliffusa.com/products/phono/phonoIS.pdf"],
    "RCA-silver-catalog.jpg": [
        "https://cdn.othoba.com/images/thumbs/1070358_5pcs-female-rca-socket-panel-mount-chassis-rca-socket-connector-metal-body-for-audio-video-tv-speake.jpeg",
        "https://res.cloudinary.com/rspoc/image/upload/f_auto/q_auto/v1676874098/F0411071-01.webp",
        "https://images.nexusapp.co/assets/55/3d/83/317946626.jpg",
        "https://www.shoptronica.com/ficheros/RCA%20Panel.jpg",
        "https://i.ebayimg.com/images/g/MCkAAOSw29tjxLr0/s-l960.jpg",
    ],
    "RCA-silver-reference.pdf": ["https://media.distrelec.com/Web/Downloads/_t/ds/411081_eng_tds.pdf"],
})
OriginalRequest = urllib.request.Request
def request(*args, **kwargs):
    headers = kwargs.get("headers")
    if headers and headers.get("User-Agent") == "HomeStore-OfflinePack/1.0":
        kwargs["headers"] = dict(headers, **{"User-Agent": "Mozilla/5.0"})
    return OriginalRequest(*args, **kwargs)
def main():
    source = BASE / "HomeStore-drivers-connectors-6-catalog-source.zip"
    output = BASE / "HomeStore-drivers-connectors-6-catalog-offline.zip"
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
