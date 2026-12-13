"""Compares cssdiff a11y's no-name and img-alt findings with the unnamed
elements of Chrome's accessibility tree (chrome-names.mjs).

usage: python3 -I bench/names-check.py chrome-names.json cssdiff-a11y.json
"""

import json
import sys

chrome = json.load(open(sys.argv[1]))
cssdiff = json.load(open(sys.argv[2]))
ours = {
    (p["page"], f["path"])
    for p in cssdiff["pages"]
    for f in p["findings"]
    if f["rule"] in ("no-name", "img-alt")
}
theirs = {(page, path) for page, found in chrome.items() for path in found}
print(f"Chrome {len(theirs)}, cssdiff {len(ours)}, both {len(theirs & ours)}")
for page, path in sorted(theirs - ours):
    print(f"  only Chrome:  {page} {path} ({chrome[page][path]})")
for page, path in sorted(ours - theirs):
    print(f"  only cssdiff: {page} {path}")
