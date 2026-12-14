"""Compares cssdiff with Chrome (chrome-targets.mjs) on where a pointer lands
and how many rows of text an element holds.

Hit areas (examples/hits.rs): each target's box, agreeing when every edge is
within 1px (Chrome's is sampled on a 1px grid). Rows: a `cssdiff layout --json
--config` report, where a `single-line` "wraps onto N lines" finding means N
rows and no finding one (or none, without text).

usage: python3 -I bench/targets-check.py chrome.json [--hits hits.json] [--layout report.json]
"""

import json
import re
import sys


def main() -> int:
    args = sys.argv[1:]
    chrome = json.load(open(args[0]))
    opts = dict(zip(args[1::2], args[2::2]))
    bad = 0
    if "--hits" in opts:
        ours = json.load(open(opts["--hits"]))
        same = 0
        for page, found in chrome.items():
            mine = ours.get(page, {})
            for path, box in found["hits"].items():
                got = mine.get(path)
                edges = None
                if got:
                    edges = [
                        abs(got[0] - box[0]),
                        abs(got[1] - box[1]),
                        abs(got[0] + got[2] - box[0] - box[2]),
                        abs(got[1] + got[3] - box[1] - box[3]),
                    ]
                if edges and max(edges) <= 1.0:
                    same += 1
                else:
                    bad += 1
                    print(f"hit area differs: {page} {path} chrome {box} cssdiff {got}")
        print(f"hit areas: {same} of {same + bad} within 1px")
    if "--layout" in opts:
        report = json.load(open(opts["--layout"]))
        wraps: dict[tuple[str, str], int] = {}
        for page in report["pages"]:
            for f in page["findings"]:
                m = re.match(r"wraps onto (\d+) lines", f["subject"])
                if f["rule"] == "single-line" and m:
                    wraps[(page["page"].split("/")[-1], f["path"])] = int(m.group(1))
        same = total = 0
        for page, found in chrome.items():
            for path, rows in found["rows"].items():
                total += 1
                mine = wraps.get((page, path), 1)
                if mine == max(rows, 1):
                    same += 1
                else:
                    print(f"rows differ: {page} {path} chrome {rows} cssdiff {mine}")
        bad += total - same
        print(f"rows: {same} of {total} agree")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
