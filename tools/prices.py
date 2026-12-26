"""Build an optional offline price snapshot from StashSage's public mobile data.

Run after tools/dictionaries.py. Reads only JSON and little-endian arrays.
"""
import gzip
import hashlib
import io
import json
import re
import struct
import sys
import urllib.request
import zipfile
from pathlib import Path

from dictionaries import OUT as DATA, load

URL = "https://github.com/rheinze08/StashSage/releases/download/v1.0.5/stashsage-mobile-pack-1.0.5.zip"
SHA256 = "2bcbdfd8d3c4fb1bc1ec69fd9f388e32ab02b351967927ac8cd12a792112a04a"
OUT = DATA.parent / "market"


def category(base):
    cls = base["itemClassId"].lower().replace(" ", "_")
    if cls in ("boots", "helmet", "gloves", "shield", "body_armour", "focus", "buckler"):
        defs = [key for key in ("ar", "ev", "es") if key in base.get("prop", {})]
        return cls + ("_all_three" if len(defs) == 3 else "_" + "_".join(defs) + "_only")
    if cls == "jewel":
        return base["name"].lower().replace(" ", "_")
    if cls == "toweraugmentation":
        return "tablet_" + base["name"].split(" ")[0].lower()
    if cls.endswith(("_sword", "_mace")):
        return cls.split("_")[-1] + "_" + cls
    return {"warstaff": "quarterstaff", "traptool": "trap"}.get(cls, cls)


def normalize(name):
    return name.lower().replace("+#", "#").strip()


def convert(archive, path, key, templates):
    folder = f"{path}{key}/"
    model = json.loads(archive.read(folder + "model.json"))["knn"]
    names = {normalize(f): i for i, f in enumerate(model["features"])}
    ids = {tid: names[normalize(text)] for text, entries in templates.items()
           if normalize(text) in names for tid, _, _ in entries}
    width = len(model["features"])
    matrix = struct.iter_unpack(f"<{width}f", archive.read(folder + "knn.f32"))
    prices = struct.iter_unpack("<f", archive.read(folder + "prices.f32"))
    # Undo the published feature scaling. Store only nonzero modifiers.
    params = [(i, s / w, a) for i, (s, w, a) in enumerate(
        zip(model["scale"], model["sqrt_weights"], model["mean"], strict=True)
    ) if w]
    rows = []
    for (price,), row in zip(prices, matrix, strict=True):
        if price <= 0:
            continue
        sparse = [[i, round(value, 3)] for i, scale, mean in params
                  if abs(value := row[i] * scale + mean) > 0.0005]
        rows.append([round(price, 3), sparse])
    dump = json.dumps([ids, rows], separators=(",", ":"), allow_nan=False).encode()
    (OUT / f"{key}.gz").write_bytes(gzip.compress(dump, compresslevel=5, mtime=0))
    return len(rows)


if __name__ == "__main__":
    data = Path(sys.argv[1]).read_bytes() if len(sys.argv) > 1 else urllib.request.urlopen(URL).read()
    if hashlib.sha256(data).hexdigest() != SHA256:
        raise ValueError("Unexpected StashSage archive checksum")
    OUT.mkdir(exist_ok=True)
    with zipfile.ZipFile(io.BytesIO(data)) as archive:
        path = next(p.removesuffix("manifest.json") for p in archive.namelist()
                    if p.endswith("/manifest.json"))
        manifest = json.loads(archive.read(path + "manifest.json"))
        keys = manifest["models"]
        assert all(re.fullmatch(r"[a-z0-9_-]+", k) for k in keys)
        bases = {i["name"]: category(i) for i in load("en/base-items")
                 if i.get("name") and category(i) in keys}
        index = {"league": manifest["league"]["label"],
                 "date": manifest["league"]["trained_at"][:10], "bases": bases}
        templates = json.loads(gzip.decompress((DATA / "en.json.gz").read_bytes()))[1]
        count = sum(convert(archive, path, key, templates) for key in keys)
        (OUT / "index.json").write_text(json.dumps(index, ensure_ascii=False), encoding="utf-8")
        print(count, "samples,", len(bases), "bases,", len(keys), "models")
