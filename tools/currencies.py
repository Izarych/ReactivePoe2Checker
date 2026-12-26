"""Rebuild Trade exchange IDs and the currency icon strip (icons require Pillow)."""
import io
import json
import urllib.request
from pathlib import Path

OUT = Path(__file__).resolve().parents[1] / "assets"
SIZE = 40


def download(url):
    request = urllib.request.Request(url, headers={
        "User-Agent": "ReactivePoe2Checker (+https://github.com/Izarych/ReactivePoe2Checker)"
    })
    with urllib.request.urlopen(request, timeout=30) as response:
        return response.read()


def exchange_ids(groups):
    ids = {x["text"]: x["id"] for group in groups for x in group["entries"]
           if x["id"] != "sep" and x.get("text")}
    (OUT.parent / "data" / "exchange.json").write_text(
        json.dumps(ids, indent=2, sort_keys=True, ensure_ascii=False) + "\n",
        encoding="utf-8", newline="\n"
    )
    print(f"Prepared {len(ids)} exchange IDs")


def main():
    from PIL import Image

    data = json.loads(download("https://www.pathofexile.com/api/trade2/data/static"))
    exchange_ids(data["result"])
    group = next(group for group in data["result"] if group["id"] == "Currency")
    entries = sorted((item for item in group["entries"] if item.get("image")),
                     key=lambda item: item["id"])
    strip = Image.new("RGBA", (SIZE * len(entries), SIZE))
    labels = []
    for i, item in enumerate(entries):
        raw = download("https://web.poecdn.com/" + item["image"].lstrip("/"))
        image = Image.open(io.BytesIO(raw)).convert("RGBA")
        # Ignore faint shadows when fitting orbs of different shapes into one cell.
        bounds = image.getchannel("A").point(lambda a: 255 if a > 32 else 0).getbbox()
        icon = image.crop(bounds)
        icon.thumbnail((SIZE - 2, SIZE - 2), Image.Resampling.LANCZOS)
        strip.paste(icon, (SIZE * i + (SIZE - icon.width) // 2, (SIZE - icon.height) // 2))
        labels.append([item["id"], item["text"]])
    (OUT / "currencies.rgba").write_bytes(strip.tobytes())
    (OUT / "currencies.json").write_text(
        json.dumps(labels, indent=2) + "\n", encoding="utf-8", newline="\n"
    )
    print(f"Prepared {len(labels)} currency icons")


if __name__ == "__main__":
    main()
