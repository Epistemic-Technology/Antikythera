"""Count how many tournament decks play each card.

Usage: play-rates.py <dir of tournament .json files> <format name> > out.tsv

The input files are in the layout of github.com/Jiliac/MTGODecklistCache
(`Tournaments/<source>/<year>/<month>/<day>/<event>.json`, each with a
`Decks` list of `Mainboard` and `Sideboard` entries). A deck counts a card
once, main deck or sideboard; `copies` adds up every copy. Names are the
front face's, with a printing suffix such as "(WAR) 61" removed.
"""
import collections
import glob
import json
import re
import sys

src, fmt = sys.argv[1], sys.argv[2]
decks = events = 0
first = last = None
count = collections.Counter()
copies = collections.Counter()
for path in sorted(glob.glob(f"{src}/*.json")):
    with open(path, encoding="utf-8") as f:
        event = json.load(f)
    events += 1
    day = (event["Tournament"].get("Date") or "")[:10]
    if day:
        first = min(first or day, day)
        last = max(last or day, day)
    for deck in event["Decks"]:
        decks += 1
        names = set()
        for part in ("Mainboard", "Sideboard"):
            for card in deck.get(part) or []:
                name = re.sub(r" \([A-Z0-9]+\) \S+$", "", card["CardName"])
                name = name.split(" // ")[0].strip()
                names.add(name)
                copies[name] += card["Count"]
        for name in names:
            count[name] += 1
print(f"# {fmt}: {events} events, {decks} decks, {first} to {last}")
print("# source: github.com/Jiliac/MTGODecklistCache (melee.gg, GetPaird)")
print("card\tdecks\tcopies")
for name, n in sorted(count.items(), key=lambda kv: (-kv[1], kv[0])):
    print(f"{name}\t{n}\t{copies[name]}")
