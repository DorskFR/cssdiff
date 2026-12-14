"""Compares cssdiff's single-line, tap-target and row-mismatch findings with
what Chrome draws (chrome-flow.mjs), page by page.

Chrome's verdicts, from its measurements:
  single-line  "wraps" when the element's own text (positioned boxes left out)
               takes two rows or more; "clipped" when a box without an
               ellipsis cuts it, nothing when the box has one (the fixtures'
               config allows truncation); else "spills" when the visible text
               reaches 0.5 px past the element's box.
  tap-target   "overlaps" on the later of two targets whose hit areas share
               more than 1 px each way (Chrome's areas are sampled on a 1 px
               grid: touching neighbours share a sampled row).
  row-mismatch on the right one of two buttons or composite controls, members
               of the same composite or of none, side by side (0 to 32 px apart,
               sharing half the shorter height) in one line: their common
               ancestor lays both branches side by side, and each box on the way
               down is in flow and a lone child or laid out side by side too:
               "height" when heights differ by 1 px, "baseline" when their
               first own text lines start 1 px apart.
Every cssdiff severity counts as reported.

usage: python3 -I bench/flow-check.py chrome.json report.json
"""

import json
import sys


def ours(finding):
    rule, subject = finding["rule"], finding["subject"]
    kinds = {
        "single-line": [("wraps", "wraps"), ("clipped", "clipped"), ("truncated", "truncated"), ("spills", "spills")],
        "tap-target": [("hit area overlaps", "overlaps")],
        "row-mismatch": [("height", "height"), ("text baseline", "baseline")],
    }
    for prefix, kind in kinds.get(rule, []):
        if subject.startswith(prefix):
            return (rule, finding["path"], kind)
    return None


def related(a, b):
    return a == b or a.startswith(b + "/") or b.startswith(a + "/")


def one_line(ca, cb):
    keys_b = {s["parent"] for s in cb["chain"]}
    common = next((s["parent"] for s in ca["chain"] if s["parent"] in keys_b), None)
    if common is None:
        return False
    for chain in (ca["chain"], cb["chain"]):
        for step in chain:
            ok = not step["positioned"] and ((step["parent"] != common and step["wrapper"]) or step["side"])
            if not ok:
                return False
            if step["parent"] == common:
                break
    return True


def chrome_verdicts(page):
    found = set()
    for path, line in page["lines"].items():
        if line["rows"] > 1:
            found.add(("single-line", path, "wraps"))
        cut = line["cut"]
        if cut and not cut["ellipsis"]:
            found.add(("single-line", path, "clipped"))
        elif not cut and line["spill"] > 0.5:
            found.add(("single-line", path, "spills"))
    hits = list(page["hits"].items())
    for i, (a, ra) in enumerate(hits):
        for b, rb in hits[i + 1 :]:
            if related(a, b):
                continue
            w = min(ra[0] + ra[2], rb[0] + rb[2]) - max(ra[0], rb[0])
            h = min(ra[1] + ra[3], rb[1] + rb[3]) - max(ra[1], rb[1])
            if w > 1 and h > 1:
                found.add(("tap-target", b, "overlaps"))
    controls = page["controls"]
    for a, ca in controls.items():
        ax, ay, aw, ah = ca["box"]
        near = []
        for b, cb in controls.items():
            bx, by, bw, bh = cb["box"]
            gap = bx - (ax + aw)
            shared = min(ay + ah, by + bh) - max(ay, by)
            same = ca.get("group") == cb.get("group")
            if -0.5 <= gap <= 32 and shared >= 0.5 * min(ah, bh) and same and not related(a, b) and one_line(ca, cb):
                near.append((bx, b, cb))
        if not near:
            continue
        _, b, cb = min(near)
        if abs(ah - cb["box"][3]) >= 1:
            found.add(("row-mismatch", b, "height"))
        if ca["text"] is not None and cb["text"] is not None and abs(ca["text"] - cb["text"]) >= 1:
            found.add(("row-mismatch", b, "baseline"))
    return found


def main() -> int:
    chrome = json.load(open(sys.argv[1]))
    report = json.load(open(sys.argv[2]))
    mine = {p["page"]: {v for f in p["findings"] if (v := ours(f))} for p in report["pages"]}
    bad = 0
    for page in sorted(chrome):
        theirs = chrome_verdicts(chrome[page])
        got = mine.get(page, set())
        same = theirs == got
        bad += not same
        print(f"{'agree   ' if same else 'DISAGREE'} {page}: {len(theirs)} finding(s) in Chrome, {len(got)} in cssdiff")
        for v in sorted(theirs - got):
            print(f"    Chrome only:  {v}")
        for v in sorted(got - theirs):
            print(f"    cssdiff only: {v}")
    print(f"{len(chrome) - bad}/{len(chrome)} pages agree")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
