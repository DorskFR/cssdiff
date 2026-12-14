"""Writes a copy of a site with known contrast defects, from Chrome's readings
of the clean site (chrome-contrast.mjs), and the list of what it broke.

Targets are leaf text elements on one flat background that pass in Chrome,
chosen with SEED. Each gets one defect, as an !important rule on its
structural path, in a <style> appended to <head>:

  step:R     text colour moved toward or away from its background to R:1,
             across the 4.5:1 and 3:1 thresholds (some steps must pass)
  alpha      semi-transparent text, 2.5:1 once blended
  hover      2.5:1 under :hover only
  focus      2.5:1 under :focus only, on focusable controls
  theme      2.5:1 under one non-default theme only
  gradient   over a gradient whose stops are 2.2:1 and 1.8:1
  image      over an image 1.5:1 from the text, which Chrome cannot read

Only the chosen pages are written; every other file is symlinked.

usage: python3 -I bench/contrast-break.py SITE_DIR CHROME.json THEMES OUT_DIR
           [--seed N] [--pages N] [--per-page N]
writes OUT_DIR/site/ and OUT_DIR/mutations.json
"""

import argparse
import json
import os
import random
import re
import sys
from pathlib import Path

STEPS = [4.6, 4.4, 3.1, 2.9, 2.0]
KINDS = [f"step:{r}" for r in STEPS] + ["alpha", "hover", "focus", "theme", "gradient", "image"]


def parse_rgb(css: str) -> tuple[float, float, float, float]:
    m = re.fullmatch(r"rgba?\(([^)]*)\)", css.strip())
    if not m:
        raise ValueError(css)
    parts = [p.strip() for p in m.group(1).replace("/", ",").split(",")]
    r, g, b = (float(p) / 255 for p in parts[:3])
    a = float(parts[3]) if len(parts) > 3 else 1.0
    return r, g, b, a


def linear(c: float) -> float:
    return c / 12.92 if c <= 0.04045 else ((c + 0.055) / 1.055) ** 2.4


def srgb(c: float) -> float:
    c = min(max(c, 0.0), 1.0)
    return 12.92 * c if c <= 0.0031308 else 1.055 * c ** (1 / 2.4) - 0.055


def lum(rgb) -> float:
    r, g, b = (linear(c) for c in rgb[:3])
    return 0.2126 * r + 0.7152 * g + 0.0722 * b


def ratio(a, b) -> float:
    la, lb = lum(a), lum(b)
    return (max(la, lb) + 0.05) / (min(la, lb) + 0.05)


def quantize(rgb):
    return tuple(round(c * 255) / 255 for c in rgb[:3])


def hexed(rgb) -> str:
    return "#" + "".join(f"{round(c * 255):02x}" for c in rgb[:3])


def toward(moving, fixed, target: float):
    """`moving` mixed toward white or black, in linear light, until its
    contrast with `fixed` is `target`; None when out of reach."""
    lf, lm = lum(fixed), lum(moving)
    goal = (lf + 0.05) / target - 0.05 if lm < lf else target * (lf + 0.05) - 0.05
    if not 0.0 <= goal <= 1.0:
        goal = (lf + 0.05) / target - 0.05 if lm >= lf else target * (lf + 0.05) - 0.05
        if not 0.0 <= goal <= 1.0:
            return None
    lin = [linear(c) for c in moving[:3]]
    if goal >= lm:
        s = (goal - lm) / (1 - lm) if lm < 1 else 0.0
        mixed = [c + s * (1 - c) for c in lin]
    else:
        s = 1 - goal / lm if lm > 0 else 0.0
        mixed = [c * (1 - s) for c in lin]
    best = quantize([srgb(c) for c in mixed])
    for _ in range(8):
        got = ratio(best, fixed)
        if abs(got - target) < 0.02:
            break
        nudge = 1 / 255 if (got > target) == (lum(best) < lf) else -1 / 255
        best = quantize([min(max(c + nudge, 0), 1) for c in best])
    return best


def blend_alpha(fg, bg, target: float):
    lo, hi = 0.0, 1.0
    for _ in range(40):
        a = (lo + hi) / 2
        mixed = [f * a + b * (1 - a) for f, b in zip(fg[:3], bg[:3])]
        if ratio(mixed, bg) < target:
            lo = a
        else:
            hi = a
    a = round((lo + hi) / 2, 3)
    mixed = [f * a + b * (1 - a) for f, b in zip(fg[:3], bg[:3])]
    return a, ratio(mixed, bg)


def fails(r: float, needed: float) -> bool:
    return r + 0.005 < needed


def selector(path: str) -> str:
    steps = re.findall(r"/([^/\[]+)\[(\d+)\]", path)
    return " > ".join(f"{tag}:nth-of-type({n})" for tag, n in steps)


def theme_scope(theme: str, sel: str, declaration: str) -> str:
    if theme == "dark":
        return f"@media (prefers-color-scheme: dark) {{ {sel} {{ {declaration} }} }}"
    attr, value = theme.split(":", 1)[1].split("=", 1)
    root, rest = sel.split(" > ", 1)
    scope = "".join(f".{c}" for c in value.split()) if attr == "class" else f'[{attr}="{value}"]'
    return f"{root}{scope} > {rest} {{ {declaration} }}"


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("site")
    ap.add_argument("chrome")
    ap.add_argument("themes")
    ap.add_argument("out")
    ap.add_argument("--seed", type=int, default=7)
    ap.add_argument("--pages", type=int, default=6)
    ap.add_argument("--per-page", type=int, default=12)
    args = ap.parse_args()

    rng = random.Random(args.seed)
    site = Path(args.site).resolve()
    chrome = json.load(open(args.chrome))
    themes = args.themes.split(",")
    names = [t.split(":")[0] for t in themes]
    default = names[0]
    others = [(t, n) for t, n in zip(themes[1:], names[1:])]

    def opaque(css: str) -> bool:
        try:
            return parse_rgb(css)[3] == 1
        except ValueError:
            return False

    def usable(reading) -> bool:
        r, needed, kind, color, backgrounds, leaf = reading[:6]
        return kind == "flat" and leaf and r is not None and r >= needed + 0.5 and opaque(color) and opaque(backgrounds[0])

    pages = sorted(chrome[default])
    rng.shuffle(pages)
    chosen: dict[str, list[dict]] = {}
    kinds = []
    for page in pages:
        if len(chosen) == args.pages:
            break
        readings = chrome[default][page]
        paths = sorted(p for p, v in readings.items() if usable(v))
        if not paths:
            continue
        rng.shuffle(paths)
        found = []

        def themed(path: str) -> list[tuple[str, str]]:
            return [(t, n) for t, n in others if usable(chrome.get(n, {}).get(page, {}).get(path, [None, 0, "none", "", [], False]))]

        for _ in range(min(args.per_page, len(paths))):
            if not kinds:
                kinds = KINDS[:]
                rng.shuffle(kinds)
            kind = kinds.pop()
            wanted = {"focus": lambda p: readings[p][6], "theme": lambda p: bool(themed(p))}.get(kind, lambda p: True)
            path = next((p for p in paths if wanted(p)), None)
            if path is None:
                kind = {"focus": "hover", "theme": "alpha"}[kind]
                path = paths[0]
            paths.remove(path)
            theme_options = themed(path)
            r, needed, _, color, backgrounds = readings[path][:5]
            fg, bg = parse_rgb(color), parse_rgb(backgrounds[0])
            sel = selector(path)
            m = {"page": page, "path": path, "kind": kind, "theme": default, "state": "", "needed": needed, "before": r}
            if kind.startswith("step:"):
                target = float(kind.split(":")[1])
                c = toward(fg, bg, target)
                if c is None:
                    continue
                m["ratio"] = round(ratio(c, bg), 3)
                m["css"] = f"{sel} {{ color: {hexed(c)} !important }}"
            elif kind == "alpha":
                a, got = blend_alpha(fg, bg, 2.5)
                m["ratio"] = round(got, 3)
                m["css"] = f"{sel} {{ color: rgba({', '.join(str(round(v * 255)) for v in fg[:3])}, {a}) !important }}"
            elif kind in ("hover", "focus"):
                c = toward(fg, bg, 2.5)
                if c is None:
                    continue
                m["state"] = kind
                m["ratio"] = round(ratio(c, bg), 3)
                m["css"] = f"{sel}:{kind} {{ color: {hexed(c)} !important }}"
            elif kind == "theme":
                theme, name = rng.choice(theme_options)
                t_reading = chrome[name][page][path]
                t_fg, t_bg = parse_rgb(t_reading[3]), parse_rgb(t_reading[4][0])
                c = toward(t_fg, t_bg, 2.5)
                if c is None:
                    continue
                m["theme"] = name
                m["needed"] = t_reading[1]
                m["before"] = t_reading[0]
                m["ratio"] = round(ratio(c, t_bg), 3)
                m["css"] = theme_scope(theme, sel, f"color: {hexed(c)} !important")
            elif kind == "gradient":
                stops = [toward(bg, fg, 2.2), toward(bg, fg, 1.8)]
                if None in stops:
                    continue
                m["ratio"] = round(min(ratio(fg, s) for s in stops), 3)
                m["css"] = f"{sel} {{ background-image: linear-gradient({hexed(stops[0])}, {hexed(stops[1])}) !important }}"
            elif kind == "image":
                c = toward(bg, fg, 1.5)
                if c is None:
                    continue
                svg = f"<svg xmlns='http://www.w3.org/2000/svg' width='8' height='8'><rect width='8' height='8' fill='{hexed(c)}'/></svg>"
                m["ratio"] = round(ratio(fg, c), 3)
                m["css"] = f'{sel} {{ background-image: url("data:image/svg+xml,{svg.replace("#", "%23")}") !important }}'
            m["expected"] = "fail" if fails(m["ratio"], m["needed"]) else "pass"
            found.append(m)
        if found:
            chosen[page] = found

    out = Path(args.out)
    if out.exists() and any(out.iterdir()):
        sys.exit(f"{out} is not empty")
    copy = out / "site"
    for dirpath, dirnames, filenames in os.walk(site):
        rel = Path(dirpath).relative_to(site)
        (copy / rel).mkdir(parents=True, exist_ok=True)
        for f in filenames:
            source, rel_file = Path(dirpath) / f, (rel / f).as_posix()
            if f.endswith((".html", ".htm")):
                if rel_file not in chosen:
                    continue
                html = source.read_text(encoding="utf-8")
                style = "<style>\n" + "\n".join(m["css"] for m in chosen[rel_file]) + "\n</style>"
                lower = html.lower()
                at = lower.rfind("</head>")
                if at < 0:
                    at = lower.find("<body")
                if at < 0:
                    doctype = re.match(r"\s*<!doctype[^>]*>", lower)
                    at = doctype.end() if doctype else 0
                (copy / rel_file).write_text(html[:at] + style + html[at:], encoding="utf-8")
            else:
                (copy / rel_file).symlink_to(source)
    mutations = [m for page in sorted(chosen) for m in chosen[page]]
    json.dump(mutations, open(out / "mutations.json", "w"), indent=1)
    counts: dict[str, int] = {}
    for m in mutations:
        counts[m["kind"]] = counts.get(m["kind"], 0) + 1
    print(f"{len(mutations)} defects on {len(chosen)} pages: " + ", ".join(f"{k} {v}" for k, v in sorted(counts.items())))


main()
