"""Check `cssdiff layout` geometry findings against Chrome's boxes.

usage: python3 -I geometry-check.py chrome-boxes.json layout.json

Re-measures each finding in Chrome's getBoundingClientRect() at the same
widths and counts the findings Chrome's boxes confirm. Findings on anonymous
blocks or text lines have no Chrome box and are left out.
"""

import json
import re
import sys
from collections import Counter

chrome = json.load(open(sys.argv[1]))
report = json.load(open(sys.argv[2]))


def key(label):
    parts = []
    for step in label.split(" > "):
        tag = re.match(r"[a-z][a-z0-9-]*", step)
        if not tag or "(anonymous)" in step:
            return None
        index = re.search(r"\[(\d+)\]$", step)
        parts.append(f"{tag.group(0)}[{index.group(1) if index else 1}]")
    return "/" + "/".join(parts)


def overlap(a, b):
    w = min(a[0] + a[2], b[0] + b[2]) - max(a[0], b[0])
    h = min(a[1] + a[3], b[1] + b[3]) - max(a[1], b[1])
    return min(w, h)


def confirm(rule, subject, me, boxes, options):
    other = None
    m = re.match(r"(?:overlaps|height differs from|text baseline differs from) (.*)$", subject)
    if m:
        other = boxes.get(key(m.group(1)) or "")
        if other is None:
            return None
    if rule == "overlap":
        return overlap(me, other) > 0.5
    if rule == "row-mismatch" and subject.startswith("height"):
        return abs(me[3] - other[3]) >= 1
    if rule == "tap-target":
        return min(me[2], me[3]) < options["tap"]
    if rule == "near-align":
        m = re.match(r"(left|right) edge not aligned with (.*)$", subject)
        above = boxes.get(key(m.group(2)) or "")
        if above is None:
            return None
        off = me[0] - above[0] if m.group(1) == "left" else (me[0] + me[2]) - (above[0] + above[2])
        return 0.5 < abs(off) <= options["align"]
    return None


options = {"tap": 24, "align": 4}
verdicts = Counter()
examples = []
for page in report["pages"]:
    widths = chrome.get(page["page"], {})
    for f in page["findings"]:
        me_key = key(f["element"])
        for lo, hi in f["widths"]:
            for width, boxes in widths.items():
                if not lo <= int(width) <= hi:
                    continue
                me = boxes.get(me_key or "")
                if me is None:
                    continue
                v = confirm(f["rule"], f["subject"], me, boxes, options)
                if v is None:
                    continue
                verdicts[(f["rule"], f["severity"], v)] += 1
                if not v and len(examples) < 12:
                    examples.append((page["page"], width, f["rule"], f["element"][-80:], f["subject"][-90:]))

rules = sorted({(r, s) for r, s, _ in verdicts})
print(f"{'rule':<14}{'severity':<11}{'confirmed':>10}{'not':>6}")
for r, s in rules:
    yes, no = verdicts[(r, s, True)], verdicts[(r, s, False)]
    print(f"{r:<14}{s:<11}{yes:>10}{no:>6}")
for e in examples:
    print("not confirmed:", *e)
