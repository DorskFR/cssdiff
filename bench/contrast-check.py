"""Compares every text element's contrast in cssdiff (examples/contrast.rs) with
Chrome's (chrome-contrast.mjs): ratio, threshold, verdict and certainty, then
prints the confusion table with Chrome as the reference and "fails" as the
positive class.

usage: python3 -I bench/contrast-check.py chrome.json cssdiff.json
       python3 -I bench/contrast-check.py [-v] NAME=chrome.json,cssdiff.json ...
"""

import collections
import json
import sys

TOLERANCE = 0.05
COLUMNS = ["true fail", "true pass", "false positive", "false negative", "unverified", "uncertain"]


def fails(ratio: float, needed: float) -> bool:
    return ratio + 0.005 < needed


def compare(chrome: dict, ours: dict, verbose: bool) -> collections.Counter:
    confusion: collections.Counter[str] = collections.Counter()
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
                    reading[2] == "flat"
                    and abs(reading[0] - mine[path][0]) <= TOLERANCE
                    and fails(reading[0], reading[1]) == fails(mine[path][0], mine[path][1])
                    for c, reading in found.items()
                    if c.startswith(path + "/")
                ):
                    count["same as the text inside, named on its container"] += 1
                    confusion["named on a container"] += 1
                else:
                    count["only cssdiff"] += 1
                    confusion["only cssdiff"] += 1
                    examples["only cssdiff"].append(f"{page} {path}")
            for path in only_chrome:
                count["only Chrome"] += 1
                confusion["only Chrome"] += 1
                if found[path][2] == "flat" and fails(found[path][0], found[path][1]):
                    confusion["only Chrome, failing"] += 1
                examples["only Chrome"].append(f"{page} {path}")
            for chrome_path, path in pairs:
                c_ratio, c_needed, kind = found[chrome_path][:3]
                m_ratio, m_needed, unknown = mine[path]
                where = f"{page} {path}: Chrome {c_ratio} ({kind}, needs {c_needed}), cssdiff {m_ratio} ({'unknown' if unknown else 'definite'}, needs {m_needed})"
                if kind == "flat":
                    c_fails = fails(c_ratio, c_needed)
                    if unknown:
                        key = "Chrome definite, cssdiff unknown"
                        confusion["unverified"] += 1
                        if c_fails:
                            confusion["unverified, Chrome fails"] += 1
                    else:
                        m_fails = fails(m_ratio, m_needed)
                        confusion[
                            ("true fail" if c_fails else "false positive")
                            if m_fails
                            else ("false negative" if c_fails else "true pass")
                        ] += 1
                        if c_needed != m_needed:
                            key = "different threshold"
                        elif c_fails != m_fails:
                            key = "different verdict"
                        elif abs(c_ratio - m_ratio) > TOLERANCE:
                            key = "same verdict, ratio off by more than 0.05"
                        else:
                            key = "same ratio and verdict" + (" (fails)" if c_fails else "")
                else:
                    key = f"both uncertain ({kind})" if unknown else f"Chrome uncertain ({kind}), cssdiff definite"
                    confusion["uncertain"] += 1
                count[key] += 1
                examples[key].append(where)
        if verbose:
            print(f"{theme}: {sum(count.values())} text elements")
            for key, n in sorted(count.items(), key=lambda kv: -kv[1]):
                print(f"  {n:6}  {key}")
                if not key.startswith(("same", "both uncertain", "named on")):
                    for e in examples[key][:3]:
                        print(f"            {e}")
    return confusion


def percent(part: int, whole: int) -> str:
    return f"{100 * part / whole:.2f}%" if whole else "n/a"


def table(rows: list[tuple[str, collections.Counter]]) -> None:
    print("| Site | " + " | ".join(c.capitalize() for c in COLUMNS) + " | Precision | Recall | False-positive rate |")
    print("|---" * (len(COLUMNS) + 4) + "|")
    for name, c in rows:
        cells = [f"{c[k]:,}" for k in COLUMNS]
        cells[4] = f"{c['unverified']:,} ({c['unverified, Chrome fails']:,} failing in Chrome)"
        tf, fp, fn, tp = c["true fail"], c["false positive"], c["false negative"], c["true pass"]
        print(
            f"| {name} | "
            + " | ".join(cells)
            + f" | {percent(tf, tf + fp)} | {percent(tf, tf + fn)} | {percent(fp, fp + tp)} ({fp:,} of {fp + tp:,}) |"
        )
    print()
    print("Not paired, per site: named on a container of the text / only Chrome (failing in Chrome) / only cssdiff")
    for name, c in rows:
        print(f"  {name}: {c['named on a container']:,} / {c['only Chrome']:,} ({c['only Chrome, failing']:,}) / {c['only cssdiff']:,}")


def main() -> None:
    args = sys.argv[1:]
    verbose = "-v" in args
    args = [a for a in args if a != "-v"]
    if len(args) == 2 and "=" not in args[0]:
        sites = [("site", args[0], args[1])]
        verbose = True
    else:
        sites = []
        for a in args:
            name, files = a.split("=", 1)
            chrome, ours = files.split(",")
            sites.append((name, chrome, ours))
    rows = []
    total: collections.Counter[str] = collections.Counter()
    for name, chrome, ours in sites:
        if verbose:
            print(f"== {name}")
        c = compare(json.load(open(chrome)), json.load(open(ours)), verbose)
        rows.append((name, c))
        total.update(c)
    if len(rows) > 1:
        rows.append(("total", total))
    if verbose:
        print()
    table(rows)


main()
