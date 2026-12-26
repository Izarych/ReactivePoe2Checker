"""Rebuild the embedded dictionaries (Python 3.11+, no packages required).

Only run when updating the Sidekick snapshot. No game files or network access
are required to parse an item at runtime.
"""
import concurrent.futures
import gzip
import json
import re
import urllib.request
from pathlib import Path

REV = "7b9dce288bbfcb5138f752be57651735d9d3767f"
ROOT = f"https://raw.githubusercontent.com/Sidekick-Poe/Sidekick/{REV}/data/poe2"
OUT = Path(__file__).resolve().parents[1] / "data"
LANGUAGES = "en de es fr ja ko pt ru th zh".split()
RARITIES = "Normal Magic Rare Unique Currency Gem DivinationCard".split()


def categories():
    types = {
        "Ring": "accessory.ring", "Amulet": "accessory.amulet", "Belt": "accessory.belt",
        "Body Armour": "armour.chest", "Jewel": "jewel", "TowerAugmentation": "map.tablet",
        "TrapTool": "weapon.trap", "LifeFlask": "flask.life", "ManaFlask": "flask.mana",
        "UtilityFlask": "flask.charm", "FishingRod": "weapon.rod", "Map": "map.waystone",
    }
    for name in "Gloves Boots Helmet Shield Quiver Buckler Focus".split():
        types[name] = "armour." + name.lower()
    for name in "Bow Crossbow Sceptre Wand Staff Warstaff Spear Dagger Talisman Claw Flail".split():
        types[name] = "weapon." + name.lower()
    for kind in ("One", "Two"):
        for weapon in ("Mace", "Sword", "Axe"):
            types[f"{kind} Hand {weapon}"] = "weapon." + (kind + weapon).lower()
    return {i["id"]: types[i["itemClassId"]] for i in load("en/base-items")
            if i["itemClassId"] in types}


def load(name):
    with urllib.request.urlopen(f"{ROOT}/{name}.json", timeout=60) as response:
        return json.load(response)


def keys(item):
    for field in ("uniqueIds", "tradeStaticId", "baseItemIds"):
        if ids := item.get(field):
            return [(field, key) for key in ([ids] if isinstance(ids, str) else ids)]
    return []


def priority(text):
    text = text.lower()
    for score, pattern in [
        (100, "to level of all|increased movement speed|^# to spirit$"),
        (85, "maximum life|maximum energy shield|all elemental resistances|attack speed|cast speed"),
        (75, "physical damage|critical hit|spell damage|adds # to #|chaos resistance|rarity of items"),
        (65, "resistance|increased energy shield|increased armour|increased evasion"),
        (50, "strength|intelligence|dexterity|maximum mana|damage"),
    ]:
        if re.search(pattern, text):
            return score
    return 10


def labels(lang, texts):
    return {
        "language": lang,
        "rarity": texts["itemPropertyRarity"],
        "values": {texts["itemPropertyRarity" + key]: key for key in RARITIES},
        "level": texts["itemPropertyLevel"],
        "ilvl": texts["itemPropertyItemLevel"],
        "quality": texts["itemPropertyQuality"],
        "armour": texts["itemPropertyArmour"],
        "evasion": texts["itemPropertyEvasionRating"],
        "shield": texts["itemPropertyEnergyShield"],
        "sockets": texts["itemPropertySockets"],
        "spirit": texts["itemPropertySpirit"],
        "requires": texts["itemPropertyRequires"].rstrip(":： "),
        "tier": texts["itemPropertyMapTier"],
        "corrupted": texts["itemPropertyCorrupted"],
        "twice_corrupted": texts["itemPropertyTwiceCorrupted"],
        "mirrored": texts["itemPropertyMirrored"],
        "aps": texts["itemPropertyAttacksPerSecond"],
        "crit": texts["itemPropertyCriticalStrikeChance"],
        "physical": texts["itemPropertyPhysicalDamage"],
        "elemental": [texts[f"itemProperty{kind}Damage"] for kind in ("Elemental", "Fire", "Cold", "Lightning")],
        "chaos": texts["itemPropertyChaosDamage"],
        "prefix": texts["modDescriptionPrefix"].split("#")[0].rstrip(' "«「'),
        "suffix": texts["modDescriptionSuffix"].split("#")[0].rstrip(' "«「'),
        "fractured": texts["modDescriptionFractured"].replace("#", "").strip(),
        "desecrated": texts["modDescriptionDesecrated"].replace("#", "").strip(),
        "crafted": texts["modDescriptionCrafted"].replace("#", "").strip(),
        "implicit": texts["modDescriptionImplicit"],
        "unidentified": texts["itemPropertyUnidentified"],
    }


def generate(lang):
    texts = load(f"{lang}/texts")
    items = {}
    for local in english if lang == "en" else load(f"{lang}/items"):
        item = local if lang == "en" else next(
            (by_id[k] for k in keys(local) if k in by_id), None
        )
        if not item or not local.get("name"):
            continue
        trade = next(iter(item.get("tradeItems", [])), {})
        name = item["name"]
        unique = bool(item.get("uniqueIds") or trade.get("isUnique"))
        # A localized base may share a list of IDs with its uniques. Verify both
        # the English name and the item kind before associating a market price.
        scout = next((i for i in item.get("scout", []) if i in prices
                      and (prices[i].get("name") if unique else prices[i]["text"]) == name
                      and bool(prices[i].get("isCurrency")) != unique), None)
        if trade or scout:
            category = next((classes[k] for k in item.get("baseItemIds", []) if k in classes), None)
            items[("u:" if unique else "b:") + local["name"]] = [
                name, trade.get("type") or name, scout, category
            ]

    stats = {}
    for stat in en_stats if lang == "en" else load(f"{lang}/trade-stats"):
        key, text = stat["id"], stat["text"]
        if key.startswith("skill."):
            stats.setdefault(text.strip(), []).append([key, 0, False])
            continue
        if ".stat_" not in key or stat.get("options") or "\n" in text:
            continue
        english_text = by_stat.get(key, "")
        local = english_text.endswith(" (Local)")
        if local:
            text = re.sub(r"\s*[(（][^()（）]+[)）]$", "", text)
        # Several types (implicit, explicit, rune, ...) may share a translation.
        stats.setdefault(text, []).append([key, priority(english_text), local])
    encoded = json.dumps([items, stats], ensure_ascii=False, separators=(",", ":")).encode()
    (OUT / f"{lang}.json.gz").write_bytes(gzip.compress(encoded, mtime=0))
    print(lang, len(items), "items,", len(stats), "stat templates")
    return labels(lang, texts)


if __name__ == "__main__":
    OUT.mkdir(exist_ok=True)
    with concurrent.futures.ThreadPoolExecutor(5) as pool:
        classes = categories()
        english, en_stats, scout_items = pool.map(load, ["en/items", "en/trade-stats", "scout-items"])
        prices = {i["itemId"]: i for i in scout_items}
        by_id = {k: i for i in english for k in keys(i)}
        by_stat = {i["id"]: i["text"] for i in en_stats}
        headers = list(pool.map(generate, LANGUAGES))
    (OUT / "languages.json").write_text(
        json.dumps(headers, indent=2, ensure_ascii=False) + "\n", encoding="utf-8", newline="\n"
    )
