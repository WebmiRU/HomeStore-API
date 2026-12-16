#!/usr/bin/env python3
"""Add verified local media to the existing buzzer and relay item packs."""
import importlib.util
import json
import pathlib
import sys
import zipfile
import urllib.request
import urllib.parse
from html.parser import HTMLParser

BASE = pathlib.Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location("offline_builder", BASE / "make-homestore-offline.py")
builder = importlib.util.module_from_spec(spec)
spec.loader.exec_module(builder)

HCM_SERIES = "https://ruelectronics.com/files/Datasheet_HCM12X-2525361c400af60d651fafd28958198b.pdf"
SRD = "https://techfun.cz/wp-content/uploads/2021/03/SRD-05VDC-SL-C-Datasheet.pdf"
SRA = "https://www.electronicaembajadores.com/datos/pdf1/rl/rl4a/sra_series_songle.pdf"
T73_DRAWING = "https://www.energy-m.su/published/publicdata/U363338TEST/attachments/SC/images/59113.jpg"

# First URL plus independent alternatives; never use a photo of a different
# marked relay model. Reference photos of unknown parts are explicitly labelled.
MEDIA = {
    "HCM1203X": [
        ("images", "HCM1203X.jpg", [
            "https://static.procontact74.ru/media/product/69950787-dc90-11e2-ac56-d4a0289671e7_1b5f2ea8-c8bf-11ea-80d1-e0d55e81e32a.jpeg",
            "https://www.piekarz.pl/img/offer/0/0/f_00066.jpg"], "Фото модели из каталога; производитель экземпляра не установлен."),
        ("files", "HCM1203X-datasheet.pdf", [
            "https://manuals.plus/m/4a177eac3cb319c68e866f538616238a6d34da6db4ee348fce381c11523e13a9.pdf",
            "https://www.verical.com/datasheet/bestar-electronics-indicators-and-alerts-hcm1203x-6195776.pdf",
            HCM_SERIES, "https://www.kontest.ru/datasheet/unkn0wn/hcm1203x.pdf"], "Справочный PDF модели/серии HCM. Характеристики разных производителей могут отличаться.")
    ],
    "HCM1205X": [
        ("images", "HCM1205X.jpg", [
            "https://static.procontact74.ru/media/product/cba412fd-397e-11e8-918a-00e04c130b2c_7b84ec16-57fd-11e8-8575-00e04c130b2c.jpeg",
            "https://static.rapidonline.com/catalogueimages/product/35/00/s35-0055p01wl.jpg"], "Фото модели из каталога."),
        ("files", "HCM1205X-datasheet.pdf", [
            "https://ipelectron.ru/upload/iblock/e57/e57d6007_d626_11ea_804f_94de807b8e28_8b80c3c7_d627_11ea_804f_94de807b8e28.pdf",
            HCM_SERIES, "https://www.kaili-buzzer.com/Buzzer-Datasheet/Magnetic-Buzzer/HCM12X.pdf"], "Справочный PDF модели/серии HCM.")
    ],
    "passive-40ohm": [
        ("images", "passive-buzzer-reference.jpg", [
            "https://i5.walmartimages.com/seo/Unique-Bargains-10Pcs-3V-5V-12V-42Ohm-2-Terminals-Passive-Electronic-Buzzer-12mmx8-5mm_222e119d-cbe1-4ab4-b23e-c1d98ef313fb_1.83430297bca01d5fe65027c088f6c951.jpeg"], "Справочное фото похожего пассивного зуммера 42 Ом с открытой платой. Точная модель неизвестна.")
    ],
    "SRD-03VDC-SL-C": [
        ("images", "SRD-03VDC-SL-C.jpg", [
            "https://images.tcdn.com.br/img/img_prod/751846/rele_songle_3v_10a_7350_1_092f65dff9a0324c3d2fbfb1d4511253.jpg",
            "https://mvelectronica.s3.us-east-2.amazonaws.com/productos/R3VORI/67d874d5be7ff.webp",
            "https://bizweb.dktcdn.net/100/408/906/products/3v-1-1723262381935.jpg?v=1723431036373",
            "https://www.picclickimg.com/fpIAAOSwowBbZB7v/3V-5V-6V-9V-12V-24V-48V-10A-Mini-Songle-SPDT-PCB-Relay-5.webp",
            "https://www.tinytronics.nl/image/cache/catalog/products_2024/relay-3v-250vac-10a-main-1500x1500.jpg"], "Фото модели Songle."),
        ("files", "SRD-series-datasheet.pdf", [SRD], "Оригинальная документация серии Songle SRD, включая 3 и 5 В.")
    ],
    "SRD-05VDC-SL-C": [
        ("images", "SRD-05VDC-SL-C.jpg", [
            "https://cdn.awsli.com.br/2500x2500/988/988981/produto/215473666/relay-5vdc-srd-05vdc-sl-c-gcz2arq35p.jpg",
            "https://linhkienchatluong.vn/Uploads/pic/prods/Phu-kien-dien-tu/6385905743138465091725.jpg"], "Фото модели Songle."),
        ("files", "SRD-series-datasheet.pdf", [SRD], "Оригинальная документация серии Songle SRD.")
    ],
    "SRA-05VDC-CL": [
        ("images", "SRA-05VDC-CL.jpg", ["https://bizweb.dktcdn.net/100/190/540/files/sra-05vdc-cl.jpg?v=1564975427618"], "Фото модели Songle."),
        ("files", "SRA-series-datasheet.pdf", [SRA, "https://oskolchip.ru/datasheet/SRA-05-12-24VDC-CL.pdf"], "Документация серии SRA; рейтинги контактов могут отличаться от маркировки корпуса.")
    ],
    "SRA-12VDC-CL": [
        ("images", "SRA-12VDC-CL.jpg", ["https://componenteselectronicoscr.com/assets/uploads/cc04494fb6f5fab38cbc920f0c2a01a0.jpg"], "Фото модели Songle."),
        ("files", "SRA-series-datasheet.pdf", [SRA, "https://oskolchip.ru/datasheet/SRA-05-12-24VDC-CL.pdf"], "Документация серии SRA; рейтинги контактов могут отличаться от маркировки корпуса.")
    ],
    "T73-24VDC-833H": [
        ("images", "T73-24VDC-833H.jpg", ["https://static.procontact74.ru/media/product/t2-46188.jpg"], "Фото RUICHI из каталога поставщика."),
        ("files", "T73-833H-drawing.jpg", [T73_DRAWING], "Габаритный и монтажный чертёж T73 (833H), схема контактов.")
    ]
}

class Links(HTMLParser):
    def __init__(self):
        super().__init__()
        self.urls = []
    def handle_starttag(self, tag, attrs):
        for key, value in attrs:
            if key in ("href", "data-href", "data-url", "data-src") and value:
                self.urls.append(value)

def t73_pdf_urls():
    # Resolve actual PDF links from the exact product page, not guessed paths.
    page = "https://www.promelec.ru/product/475080/"
    try:
        req = urllib.request.Request(page, headers={"User-Agent": "Mozilla/5.0"})
        with urllib.request.urlopen(req, timeout=15) as response:
            parser = Links()
            parser.feed(response.read(2*1024*1024).decode("utf-8", errors="replace"))
        return list(dict.fromkeys(urllib.parse.urljoin(page, u) for u in parser.urls
                     if urllib.parse.unquote(u).lower().split("?")[0].endswith("475080_.pdf")))
    except Exception as exc:
        print("T73 PDF link lookup:", exc, flush=True)
        return []

# A technical drawing in the Files tab must also be validated as an image.
original_validate = builder.validate
def validate(data, name, image):
    return original_validate(data, name, image or pathlib.Path(name).suffix.lower() in {".jpg",".jpeg",".png",".webp"})
builder.validate = validate

def add_media(source, target, lookup_pdf=False):
    with zipfile.ZipFile(source) as z:
        entries = {n:z.read(n) for n in z.namelist()}
    manifest = json.loads(entries["manifest.json"])
    for path in manifest["items"]:
        key = pathlib.PurePosixPath(path).stem
        item = json.loads(entries[path])
        if key not in MEDIA:
            raise ValueError("Unexpected item: "+key)
        refs = list(MEDIA[key])
        if key == "T73-24VDC-833H" and lookup_pdf:
            urls = t73_pdf_urls()
            if urls:
                refs.append(("files", "RUICHI-T73-24VDC-datasheet.pdf", urls, "PDF с карточки конкретной модели RUICHI у поставщика."))
            else:
                print("T73: exact PDF URL not found; using technical drawing.", flush=True)
        for field, name, urls, description in refs:
            item.setdefault(field, []).append({"name":name,"url":urls[0],"description":description})
            builder.ALTERNATIVES[name] = urls[1:]
        entries[path] = json.dumps(item, ensure_ascii=False, indent=2).encode("utf-8")
    with zipfile.ZipFile(target, "w", zipfile.ZIP_DEFLATED) as z:
        for name, data in entries.items():
            z.writestr(name, data)

def main():
    failed = False
    for name in ("HomeStore-buzzers-3", "HomeStore-relays-5"):
        source = BASE / (name+"-offline.zip")
        target = BASE / (name+"-with-media-source.zip")
        output = BASE / (name+"-with-media-offline.zip")
        add_media(source, target, lookup_pdf=True)
        sys.argv = [str(BASE / "make-homestore-offline.py"), str(target), "--output", str(output)]
        if builder.main():
            failed = True
    return int(failed)

if __name__ == "__main__":
    sys.exit(main())
