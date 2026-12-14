"""Scores cssdiff on the defects contrast-break.py planted: Chrome's reading of
each target (chrome-contrast.mjs, under the defect's theme or state) is the
reference, `cssdiff layout --rule contrast --json` the verdict.

Each DIR holds mutations.json, chrome.json, chrome-hover.json,
chrome-focus.json, layout.json and cssdiff.json (examples/contrast.rs).

usage: python3 -I bench/contrast-recall.py NAME=DIR ...
"""

import collections
import json
import sys
from pathlib import Path


def fails(ratio: float, needed: float) -> bool:
    return ratio + 0.005 < needed


def load(dir: Path, name: str) -> dict:
    return json.load(open(dir / name))


def judge(dir: Path) -> list[dict]:
    mutations = load(dir, "mutations.json")
    chrome = {"": load(dir, "chrome.json"), "hover": load(dir, "chrome-hover.json"), "focus": load(dir, "chrome-focus.json")}
    dump = load(dir, "cssdiff.json")
    default = next(iter(chrome[""]))
    found: dict[tuple[str, str, str], tuple[str, str]] = {}
    for page in load(dir, "layout.json")["pages"]:
        for f in page["findings"]:
            if f["rule"] == "contrast":
                key = (page["page"], f["path"], f.get("condition", ""))
                if found.get(key, ("",))[0] != "error":
                    found[key] = (f["severity"], f["subject"])
    out = []
    for m in mutations:
        theme = default if m["state"] else m["theme"]
        reading = chrome[m["state"]].get(theme, {}).get(m["page"], {}).get(m["path"])
        if reading is None:
            reference = "not listed by Chrome"
        elif reading[0] is None:
            reference = "Chrome cannot read"
        elif reading[2] == "flat" or m["kind"] == "gradient":
            reference = "fail" if fails(reading[0], reading[1]) else "pass"
        else:
            reference = f"Chrome uncertain ({reading[2]})"
        condition = f":{m['state']}" if m["state"] else ("" if m["theme"] == default else m["theme"])
        verdict, subject = found.get((m["page"], m["path"], condition), ("pass", ""))
        if verdict not in ("error", "unverified"):
            verdict = "pass"
        mine = dump.get(m["theme"], {}).get(m["page"], {}).get(m["path"]) if not m["state"] else None
        out.append({**m, "chrome": reading[:3] if reading else None, "reference": reference, "verdict": verdict, "subject": subject, "dump": mine})
    return out


def percent(part: int, whole: int) -> str:
    return f"{100 * part / whole:.1f}%" if whole else "n/a"


def rows(title: str, groups: dict[str, list[dict]]) -> None:
    print(f"| {title} | Defects | Failing in Chrome | Caught (error) | Unverified | Missed | Recall | Recall, unverified counted | Must pass | False positive |")
    print("|---" * 10 + "|")
    for name, ms in groups.items():
        bad = [m for m in ms if m["reference"] == "fail"]
        good = [m for m in ms if m["reference"] == "pass" and m["expected"] == "pass"]
        caught = sum(m["verdict"] == "error" for m in bad)
        unverified = sum(m["verdict"] == "unverified" for m in bad)
        missed = sum(m["verdict"] == "pass" for m in bad)
        fp = sum(m["verdict"] == "error" for m in good)
        print(
            f"| {name} | {len(ms)} | {len(bad)} | {caught} | {unverified} | {missed} | {percent(caught, len(bad))} "
            f"| {percent(caught + unverified, len(bad))} | {len(good)} | {fp} |"
        )


def main() -> None:
    every: list[dict] = []
    by_site: dict[str, list[dict]] = {}
    for arg in sys.argv[1:]:
        name, dir = arg.split("=", 1)
        judged = judge(Path(dir))
        for m in judged:
            m["site"] = name
        by_site[name] = judged
        every += judged
    by_site["total"] = every
    by_kind: dict[str, list[dict]] = collections.defaultdict(list)
    for m in every:
        by_kind[m["kind"]].append(m)
    rows("Site", by_site)
    print()
    rows("Defect", dict(sorted(by_kind.items())))
    print()
    off = [m for m in every if m["reference"] not in ("fail", "pass")]
    print(f"Not judged by Chrome: {len(off)}")
    for reason, ms in sorted(collections.Counter(f"{m['reference']}, {m['kind']}, cssdiff {m['verdict']}" for m in off).items()):
        print(f"  {ms:4}  {reason}")
    unmet = [m for m in every if m["reference"] in ("fail", "pass") and m["reference"] != m["expected"]]
    print(f"Chrome's verdict differs from the planted one: {len(unmet)}")
    for m in unmet:
        print(f"  {m['site']} {m['page']} {m['path']} {m['kind']}: planted {m['ratio']} ({m['expected']}), Chrome {m['chrome']}, cssdiff {m['verdict']}")
    print()
    unsure = [m for m in every if m["reference"] == "fail" and m["verdict"] == "unverified"]
    print(f"Failing in Chrome, unverified in cssdiff: {len(unsure)}, {sum(m['kind'] == 'gradient' for m in unsure)} of them over a gradient")
    for m in unsure:
        if m["kind"] != "gradient":
            print(f"  {m['site']} {m['page']} {m['path']} {m['kind']}: Chrome {m['chrome']}, cssdiff \"{m['subject']}\"")
    missed = [m for m in every if m["reference"] == "fail" and m["verdict"] == "pass"]
    print(f"False negatives (failing in Chrome, no finding from cssdiff): {len(missed)}")
    for m in missed:
        print(f"  {m['site']} {m['page']} {m['path']} {m['kind']} [{m['theme']}{' :' + m['state'] if m['state'] else ''}]: Chrome {m['chrome']}, cssdiff dump {m['dump']}")
    wrong = [m for m in every if m["reference"] == "pass" and m["verdict"] == "error"]
    print(f"False positives (passing in Chrome, error from cssdiff): {len(wrong)}")
    for m in wrong:
        print(f"  {m['site']} {m['page']} {m['path']} {m['kind']} [{m['theme']}{' :' + m['state'] if m['state'] else ''}]: Chrome {m['chrome']}, cssdiff dump {m['dump']}")


main()
