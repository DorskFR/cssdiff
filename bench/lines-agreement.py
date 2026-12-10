"""Compare Chrome's and cssdiff's line breaks block by block.

usage: python3 -I lines-agreement.py chrome-lines.json cssdiff-lines.json [tolerance-px]
"""

import json
import re
import sys
from collections import defaultdict


def norm(lines):
    return [re.sub(r"\s+", " ", line).strip() for line in lines if line.strip()]


chrome = json.load(open(sys.argv[1]))
cssdiff = json.load(open(sys.argv[2]))
tolerance = float(sys.argv[3]) if len(sys.argv) > 3 else 2.0

totals = defaultdict(lambda: {"blocks": 0, "same": 0, "clear": 0, "clear_same": 0})
missing = 0
examples = []
for page, widths in cssdiff.items():
    for width, blocks in widths.items():
        theirs = chrome.get(page, {}).get(width, {})
        for path, block in blocks.items():
            if path not in theirs:
                missing += 1
                continue
            ours, ref = norm(block["lines"]), norm(theirs[path]["lines"])
            clear = block["closest"] >= tolerance
            for key in (page, "all"):
                t = totals[key]
                t["blocks"] += 1
                t["same"] += ours == ref
                t["clear"] += clear
                t["clear_same"] += clear and ours == ref
            if ours != ref and len(examples) < 12:
                examples.append((page, width, path, round(block["closest"], 2), ref, ours))


def pct(a, b):
    return f"{100 * a / b:.1f}%" if b else "n/a"


print(f"| Page | Blocks | Same breaks | Blocks ≥ {tolerance:g}px from a break | Same breaks there |")
print("|---|---|---|---|---|")
for key in sorted(totals, key=lambda k: (k == "all", k)):
    t = totals[key]
    print(
        f"| {key} | {t['blocks']} | {t['same']} ({pct(t['same'], t['blocks'])}) "
        f"| {t['clear']} | {t['clear_same']} ({pct(t['clear_same'], t['clear'])}) |"
    )
print(f"\nblocks only cssdiff found: {missing}")
for page, width, path, closest, ref, ours in examples:
    print(f"\n{page} @ {width}px {path} (closest {closest}px)\n  chrome:  {ref}\n  cssdiff: {ours}")
