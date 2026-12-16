#!/usr/bin/env python3
"""Build a HomeStore offline item pack, retaining every original attachment or failing."""
import argparse, csv, hashlib, io, json, pathlib, sys, time, urllib.request, zipfile
from PIL import Image
from pypdf import PdfReader

MAX_FILE = 20 * 1024 * 1024
MAX_PACK = 64 * 1024 * 1024
ALTERNATIVES = {
    "2SA1015-GR-datasheet.pdf": [
        "https://www.cieri.net/Documenti/Data%20Sheets/Transistors/2SA1015%20%28Toshiba%29.pdf",
    ],
    "2SC2570A-reference-datasheet.pdf": [
        "https://www.renesas.com/en/document/dst/2sc2570ane02132-datasheet",
        "https://datasheet4u.com/pdf-down/2/S/C/2SC2570A_NEC.pdf",
    ],
    "2N2222A.jpg": [
        "https://cdn2.botland.store/92777-large_default/bipolar-transistor-npn-2n2222a-st-5pcs.jpg",
        "https://aragonelectronica.com/cdn/shop/products/imagen_2023-02-20_112153344.png?v=1676913715&width=1445",
    ],
}
def sha(data):
    return hashlib.sha256(data).hexdigest()

def validate(data, name, image):
    if not data or len(data) > MAX_FILE:
        raise ValueError("empty file or exceeds 20 MiB")
    if image:
        with Image.open(io.BytesIO(data)) as im:
            if im.format not in {"JPEG","PNG","GIF","WEBP"}:
                raise ValueError(f"unsupported image format {im.format}")
            fmt = im.format
            im.verify()
        with Image.open(io.BytesIO(data)) as im:
            im.load()
            if name.lower().endswith((".jpg", ".jpeg")) and fmt != "JPEG":
                buf = io.BytesIO()
                im.convert("RGB").save(buf, "JPEG", quality=94)
                data = buf.getvalue()
                if len(data) > MAX_FILE:
                    raise ValueError("converted image exceeds 20 MiB")
            elif fmt not in {"JPEG"} or not name.lower().endswith((".jpg", ".jpeg")):
                ext = {"PNG":".png","JPEG":".jpg","GIF":".gif","WEBP":".webp"}[fmt]
                if pathlib.Path(name).suffix.lower() != ext:
                    name = str(pathlib.Path(name).with_suffix(ext))
    elif name.lower().endswith(".pdf"):
        if not data.startswith(b"%PDF-"):
            raise ValueError("not a PDF")
        reader = PdfReader(io.BytesIO(data))
        # Many public manufacturer PDFs are encrypted only to restrict editing.
        # An empty user password is normal; preserve the original document bytes.
        if reader.is_encrypted and reader.decrypt("") == 0:
            raise ValueError("PDF requires a non-empty opening password")
        if not len(reader.pages):
            raise ValueError("PDF contains no pages")
    return data, name

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("archive", nargs="?", type=pathlib.Path)
    parser.add_argument("--output", type=pathlib.Path, help="Destination ZIP (defaults to transistor pack name)")
    args = parser.parse_args()
    try:
        import cryptography  # noqa: F401 - required by pypdf for AES PDFs
    except ImportError:
        parser.error('AES-encrypted public PDFs require cryptography. Run: py -m pip install "pypdf[crypto]" pillow')
    base = pathlib.Path(__file__).resolve().parent
    if args.archive is None:
        candidates = sorted(base.glob("HomeStore-transistors-combined-21-v2*.zip"))
        if len(candidates) != 1:
            parser.error("Pass original archive path explicitly.")
        source = candidates[0]
    else:
        source = args.archive.resolve()
    out = args.output.resolve() if args.output else source.parent / "HomeStore-transistors-21-offline.zip"
    if out == source:
        parser.error("Output must differ from the input archive.")
    report = out.with_name(out.stem + "-download-report.csv") if args.output else source.parent / "HomeStore-transistors-download-report.csv"
    cache = source.parent / "homestore-asset-cache"
    manual = source.parent / "homestore-asset-overrides"
    cache.mkdir(exist_ok=True)
    manual.mkdir(exist_ok=True)
    with zipfile.ZipFile(source) as z:
        content = {n:z.read(n) for n in z.namelist()}
    manifest = json.loads(content["manifest.json"])
    items = {n:json.loads(content[n]) for n in manifest["items"]}
    refs = []
    for item in items.values():
        for key in ("images","files"):
            refs.extend((a,key=="images") for a in item.get(key,[]))
        if item.get("vendor_logo"):
            refs.append((item["vendor_logo"],True))
    refs.extend((a,True) for a in manifest.get("vendor_logos",{}).values())
    rows, blobs = [], {}
    for idx,(a,is_image) in enumerate(refs,1):
        if not a.get("url"):
            continue
        name, url = a["name"], a["url"]
        if pathlib.Path(name).name != name or "\\" in name:
            raise ValueError("unsafe filename")
        print(f"[{idx}/{len(refs)}] {name}",flush=True)
        errors = []
        ok = False
        candidates = [("manual", None)] if (manual/name).is_file() else []
        candidates += [("web",u) for u in [url]+ALTERNATIVES.get(name,[])]
        for kind, candidate in candidates:
            try:
                if kind=="manual":
                    data = (manual/name).read_bytes()
                    chosen = "manual override"
                else:
                    chosen = candidate
                    cached = cache/(sha(candidate.encode())+".bin")
                    if cached.exists():
                        data = cached.read_bytes()
                        try:
                            data, _ = validate(data,name,is_image)
                        except Exception:
                            cached.unlink()
                            data = None
                    else:
                        data = None
                    if data is None:
                        request = urllib.request.Request(candidate, headers={
                            "User-Agent":"HomeStore-OfflinePack/1.0",
                            "Accept":"image/*" if is_image else "application/pdf,*/*;q=0.5",
                        })
                        with urllib.request.urlopen(request,timeout=35) as response:
                            if response.headers.get_content_type() in ("text/html","application/xhtml+xml"):
                                raise ValueError("HTML instead of file")
                            data = response.read(MAX_FILE+1)
                        validate(data,name,is_image)
                        cached.write_bytes(data)
                data, final_name = validate(data,name,is_image)
                expected = a.get("sha256")
                if expected and sha(data)!=expected:
                    raise ValueError("SHA-256 differs from original manifest")
                h = sha(data)
                blobs[h] = data
                a["sha256"] = h
                a["name"] = final_name
                a.pop("url")
                if name == "2N2222A.jpg" and candidate and candidate != url:
                    a["description"] = "Справочное изображение модели 2N2222A в корпусе TO-92; производитель экземпляра может отличаться."
                rows.append([name,url,chosen,"OK",""])
                ok = True
                break
            except Exception as e:
                errors.append(f"{candidate or 'manual override'}: {type(e).__name__}: {e}")
        if not ok:
            rows.append([name,url,"","FAILED","; ".join(errors)])
            print("  FAILED: "+"; ".join(errors),flush=True)
    with report.open("w",encoding="utf-8-sig",newline="") as f:
        writer=csv.writer(f,delimiter=";")
        writer.writerow(["name","original_url","source","status","details"])
        writer.writerows(rows)
    failed = sum(r[3]=="FAILED" for r in rows)
    if failed:
        print(f"{failed} failed. No incomplete ZIP was written. Report: {report}")
        print(f"Add missing files by their original names to {manual}, then rerun.")
        return 1
    def encode(v):
        return json.dumps(v,ensure_ascii=False,indent=2).encode("utf-8")
    content["manifest.json"]=encode(manifest)
    for n,item in items.items():
        content[n]=encode(item)
    for h,data in blobs.items():
        content[f"assets/{h}.bin"]=data
    if sum(map(len,content.values()))>MAX_PACK:
        raise ValueError("HomeStore uncompressed 64 MiB limit exceeded")
    temp=out.with_suffix(".tmp")
    with zipfile.ZipFile(temp,"w",zipfile.ZIP_DEFLATED) as z:
        for n,data in content.items():
            z.writestr(n,data)
    with zipfile.ZipFile(temp) as z:
        if z.testzip() is not None:
            raise ValueError("ZIP verification failed")
        for a,_ in refs:
            if "url" in a or sha(z.read("assets/"+a["sha256"]+".bin"))!=a["sha256"]:
                raise ValueError("attachment validation failed")
    temp.replace(out)
    print(f"Verified offline archive: {out} ({len(refs)} references, {len(blobs)} new unique files)")
    return 0

if __name__=="__main__":
    sys.exit(main())
