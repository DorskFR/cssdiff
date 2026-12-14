"""Compares every text element's contrast in cssdiff (examples/contrast.rs) with
Chrome's (chrome-contrast.mjs): ratio, threshold, verdict and certainty.

usage: python3 -I bench/contrast-check.py chrome.json cssdiff.json
"""

import collections
import json
import sys

chrome = json.load(open(sys.argv[1]))
ours = json.load(open(sys.argv[2]))
TOLERANCE = 0.05


def fails(ratio: float, needed: float) -> bool:
    return ratio + 0.005 < needed


for theme, pages in chrome.items():
    count: collections.Counter[str] = collections.Counter()
    examples: dict[str, list[str]] = collections.defaultdict(list)
    for page, found in pages.items():
        mine = ours.get(theme, {}).get(page, {})
        # The two can name different elements for one run of text: Chrome the
        # element holding the text node, cssdiff the element styling the run.
        only_chrome = sorted(found.keys() - mine.keys())
        only_ours = sorted(mine.keys() - found.keys())
        pairs = [(path, path) for path in found.keys() & mine.keys()]
        for path in only_ours:
            near = next((c for c in only_chrome if c.startswith(path + "/") or path.startswith(c + "/")), None)
            if near:
                only_chrome.remove(near)
                pairs.append((near, path))
                count["named on an ancestor or descendant"] += 1
            elif any(
                kind == "flat"
                and abs(ratio - mine[path][0]) <= TOLERANCE
                and fails(ratio, needed) == fails(mine[path][0], mine[path][1])
                for c, (ratio, needed, kind) in found.items()
                if c.startswith(path + "/")
            ):
                count["same as the text inside, named on its container"] += 1
            else:
                count["only cssdiff"] += 1
                examples["only cssdiff"].append(f"{page} {path}")
        for path in only_chrome:
            count["only Chrome"] += 1
            examples["only Chrome"].append(f"{page} {path}")
        for chrome_path, path in pairs:
            c_ratio, c_needed, kind = found[chrome_path]
            m_ratio, m_needed, unknown = mine[path]
            where = f"{page} {path}: Chrome {c_ratio} ({kind}, needs {c_needed}), cssdiff {m_ratio} ({'unknown' if unknown else 'definite'}, needs {m_needed})"
            if kind == "flat":
                if unknown:
                    key = "Chrome definite, cssdiff unknown"
                elif c_needed != m_needed:
                    key = "different threshold"
                elif fails(c_ratio, c_needed) != fails(m_ratio, m_needed):
                    key = "different verdict"
                elif abs(c_ratio - m_ratio) > TOLERANCE:
                    key = "same verdict, ratio off by more than 0.05"
                else:
                    key = "same ratio and verdict" + (" (fails)" if fails(c_ratio, c_needed) else "")
            elif unknown:
                key = f"both uncertain ({kind})"
            else:
                key = f"Chrome uncertain ({kind}), cssdiff definite"
            count[key] += 1
            examples[key].append(where)
    total = sum(count.values())
    print(f"{theme}: {total} text elements")
    for key, n in sorted(count.items(), key=lambda kv: -kv[1]):
        print(f"  {n:6}  {key}")
        if not key.startswith(("same", "both uncertain", "named on")):
            for e in examples[key][:3]:
                print(f"            {e}")
