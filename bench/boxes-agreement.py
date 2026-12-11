"""Compare cssdiff's element boxes with Chrome's getBoundingClientRect().

usage: python3 -I boxes-agreement.py chrome.json cssdiff.json

Counts elements Chrome renders (non-zero box), except SVG content and <br>,
split into boxes of their own, inline elements and table contents. Page
positions drift once any block above differs in height, so sizes and
positions relative to the parent element are reported apart.
"""

import json
import re
import sys
from collections import Counter, defaultdict

chrome = json.load(open(sys.argv[1]))
ours = json.load(open(sys.argv[2]))

TOLERANCES = (0.5, 1, 2)
SKIP = re.compile(r"/svg\[\d+\]/|/br\[\d+\]$|/wbr\[\d+\]$")
MEASURES = ("size", "width", "in parent")
stats = defaultdict(Counter)


def parent(path):
    return path.rsplit("/", 1)[0]


for page, widths in chrome.items():
    for width, boxes in widths.items():
        mine = ours.get(page, {}).get(width, {})
        for path, c in boxes.items():
            o = mine.get(path)
            if (c[2] == 0 and c[3] == 0) or SKIP.search(path) or o is None:
                continue
            kind = "table contents" if "/table[" in path else "inline" if o[4] else "own box"
            cp, op = boxes.get(parent(path)), mine.get(parent(path))
            d = {
                "size": max(abs(c[2] - o[2]), abs(c[3] - o[3])),
                "width": abs(c[2] - o[2]),
                "in parent": max(
                    abs((c[0] - cp[0]) - (o[0] - op[0])), abs((c[1] - cp[1]) - (o[1] - op[1]))
                )
                if cp and op
                else 0,
            }
            stats[kind]["n"] += 1
            for m in MEASURES:
                for t in TOLERANCES:
                    stats[kind][(m, t)] += d[m] <= t

header = "".join(f"{m} ≤{t}px".rjust(17) for m in MEASURES for t in TOLERANCES)
print(f"{'':<16}{'boxes':>8}{header}")
for kind in ("own box", "inline", "table contents"):
    s = stats[kind]
    if s["n"]:
        cells = "".join(f"{s[(m, t)] / s['n']:>17.1%}" for m in MEASURES for t in TOLERANCES)
        print(f"{kind:<16}{s['n']:>8}{cells}")
