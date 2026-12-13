"""Compares cssdiff's contrast findings with Chrome's (chrome-contrast.mjs), per theme.

usage: python3 -I bench/contrast-check.py chrome-contrast.json cssdiff-layout.json
"""

import json
import sys

chrome = json.load(open(sys.argv[1]))
cssdiff = json.load(open(sys.argv[2]))

ours: dict[str, set[tuple[str, str]]] = {}
for page in cssdiff["pages"]:
    for f in page["findings"]:
        if f["rule"] != "contrast":
            continue
        theme = f.get("condition", "light")
        if theme.startswith(":"):
            continue
        ours.setdefault(theme, set()).add((page["page"], f["path"]))

for theme, pages in chrome.items():
    theirs = {(page, path) for page, found in pages.items() for path in found}
    mine = ours.get(theme, set())
    if theme != "light":
        theirs -= {(p, k) for p, found in chrome["light"].items() for k in found}
    both = theirs & mine
    print(f"{theme}: Chrome {len(theirs)}, cssdiff {len(mine)}, both {len(both)}")
    for page, path in sorted(theirs - mine)[:10]:
        print(f"  only Chrome:  {page} {path} {pages[page][path]}")
    for page, path in sorted(mine - theirs)[:10]:
        print(f"  only cssdiff: {page} {path}")
