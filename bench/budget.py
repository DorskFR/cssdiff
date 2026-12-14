"""Times every cssdiff command on a generated 30-page site against its own limit.

budget.py SITE FONTS        writes the site
budget.py --time BIN SITE   times BIN on it against budget-limits.tsv; MEASURE=N prints medians of N runs instead

BASELINE=BIN2 also times BIN2, the previous release, alternating with BIN on the same machine: BIN fails
when it is more than RATIO times slower. Runner hardware varies too much for absolute limits alone.
"""

import math
import os
import pathlib
import platform
import random
import shutil
import statistics
import subprocess
import sys
import time

WORDS = (
    "account balance transfer statement history settings profile security notice "
    "payment invoice export report summary detail overview member access policy"
).split()

CSS = """
@font-face { font-family: "Site"; src: url("/fonts/DejaVuSans-Latin.ttf"); }
:root { color-scheme: light dark; --fg: #1a1a1a; --bg: #ffffff; --muted: #5c5c5c; --accent: #0052cc; }
@media (prefers-color-scheme: dark) { :root { --fg: #e8e8e8; --bg: #121212; --muted: #a0a0a0; --accent: #6ea8ff; } }
[data-theme=night] { --fg: #d0d0ff; --bg: #000018; }
body { margin: 0; font: 16px/1.5 "Site"; color: var(--fg); background: var(--bg); }
header { position: sticky; top: 0; display: flex; gap: 16px; padding: 12px 24px; background: var(--bg); border-bottom: 1px solid #ccc; }
header a { color: var(--accent); padding: 8px; }
header a:hover, header a:focus-visible { color: var(--fg); outline: 2px solid var(--accent); }
main { max-width: 960px; margin: 0 auto; padding: 24px; }
.cards { display: grid; grid-template-columns: repeat(auto-fit, minmax(220px, 1fr)); gap: 16px; }
.card { border: 1px solid #ddd; border-radius: 8px; padding: 16px; }
.card .actions { opacity: 0; } .card:hover .actions, .card:focus-within .actions { opacity: 1; }
.card h3 { margin: 0 0 8px; font-size: 1.1rem; }
.card p { color: var(--muted); margin: 0; }
form { display: grid; gap: 12px; margin: 24px 0; }
input, select { font: inherit; padding: 8px 12px; border: 1px solid #888; border-radius: 6px; }
button { font: inherit; padding: 8px 16px; border-radius: 6px; border: 0; background: var(--accent); color: #fff; }
.tag { display: inline-block; height: 22px; overflow: hidden; font-size: 12px; padding: 0 8px; border-radius: 11px; background: #eef; color: #224; }
table { border-collapse: collapse; width: 100%; } td, th { border-bottom: 1px solid #ddd; padding: 8px; text-align: left; }
footer { padding: 24px; color: var(--muted); }
@media (hover: hover) { .card { transition: box-shadow .2s; } }
@media (max-width: 600px) { header { flex-wrap: wrap; } }
"""


def sentence(rng: random.Random, n: int) -> str:
    return " ".join(rng.choice(WORDS) for _ in range(n)).capitalize() + "."


def page(rng: random.Random, i: int) -> str:
    nav = "".join(f'<a href="/p{j}.html">{rng.choice(WORDS).title()}</a>' for j in range(5))
    cards = "".join(
        f'<article class="card"><h3>{sentence(rng, 3)}</h3><p>{sentence(rng, 14)}</p>'
        f'<span class="tag">{rng.choice(WORDS)}</span>'
        f'<div class="actions"><button>Edit</button> <a href="/x{k}">Details</a></div></article>'
        for k in range(6)
    )
    rows = "".join(
        f"<tr><td>{rng.choice(WORDS)}</td><td>{rng.randint(1, 99999)}</td><td>{sentence(rng, 4)}</td></tr>"
        for _ in range(8)
    )
    paragraphs = "".join(f"<p>{sentence(rng, rng.randint(20, 60))}</p>" for _ in range(6))
    return f"""<!doctype html><html lang="en"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1"><title>Page {i}</title>
<link rel="stylesheet" href="/site.css"></head><body>
<header>{nav}</header><main><h1>{sentence(rng, 4)}</h1>{paragraphs}
<section class="cards">{cards}</section>
<form><label>Name <input type="text" name="n"></label><label>Plan <select><option>Basic</option></select></label>
<button type="submit">Save</button></form><table><tr><th>Item</th><th>Amount</th><th>Note</th></tr>{rows}</table>
</main><footer>{sentence(rng, 10)}</footer></body></html>"""


THEMES = "dark,night:data-theme=night"
STATES = "hover,focus,active"
SWEEP = "320..1440:8"
COMMANDS = {
    "layout": ["layout", "{site}", "--json"],
    "layout-conditions": ["layout", "{site}", "--json", "--theme", THEMES, "--state", STATES, "--stress", "text-spacing,text-200"],
    "layout-mobile": ["layout", "{site}", "--json", "--device", "mobile", "--theme", THEMES, "--state", STATES, "--stress", "text-spacing,text-200"],
    "layout-content": ["layout", "{site}", "--json", "--stress", "long,pseudo,numbers,no-media,none,one,many"],
    "a11y": ["a11y", "{site}", "--json"],
    "a11y-tree": ["a11y", "{site}", "--json", "--tree"],
    "diff": ["{site}", "{site}", "--a11y", "--focus", "--hover"],
    "sweep": ["layout", "{site}", "--json", "-w", SWEEP],
    "sweep-dark-hover-focus": ["layout", "{site}", "--json", "-w", SWEEP, "--theme", "dark", "--state", "hover,focus"],
}
ATTEMPTS = 3
HEADROOM = 2.5
RATIO = 1.3
SLACK = 0.05


def write_site(out: pathlib.Path, fonts: pathlib.Path) -> None:
    shutil.rmtree(out, ignore_errors=True)
    (out / "fonts").mkdir(parents=True)
    shutil.copy(fonts / "DejaVuSans-Latin.ttf", out / "fonts")
    (out / "site.css").write_text(CSS)
    rng = random.Random(7)
    for i in range(30):
        (out / f"p{i}.html").write_text(page(rng, i))


def default_artifact() -> str:
    if platform.system() == "Darwin":
        return "cssdiff-darwin-arm64"
    return f"cssdiff-{platform.machine()}-linux-gnu"


def read_limits(path: pathlib.Path, artifact: str) -> dict[str, float]:
    rows = [line.split("\t") for line in path.read_text().splitlines() if line.strip()]
    if artifact not in rows[0]:
        return {}
    col = rows[0].index(artifact)
    return {row[0]: float(row[col]) for row in rows[1:] if len(row) > col and row[col] not in ("", "-")}


def run(bin_: str, args: list[str]) -> tuple[float, str]:
    start = time.perf_counter()
    proc = subprocess.run([bin_, *args], stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, text=True)
    elapsed = time.perf_counter() - start
    if proc.returncode not in (0, 1):
        sys.exit(f"cssdiff {' '.join(args)} exited {proc.returncode}:\n{proc.stderr}")
    lines = proc.stderr.strip().splitlines()
    return elapsed, lines[-1] if lines else ""


def suggest(median: float) -> float:
    return math.ceil(round(median * HEADROOM * 20, 6)) / 20


def check(
    bin_: str, commands: dict[str, list[str]], limits: dict[str, float], baseline: str | None
) -> tuple[list[str], bool]:
    rows = ["| command | seconds | limit | previous release | ratio | result |", "|---|---|---|---|---|---|"]
    ok = True
    for name, args in commands.items():
        limit = limits.get(name, 0.0)
        best = base = math.inf
        for attempt in range(1, ATTEMPTS + 1):
            if baseline:
                elapsed, _ = run(baseline, args)
                base = min(base, elapsed)
            elapsed, summary = run(bin_, args)
            best = min(best, elapsed)
            print(f"[{elapsed:.2f}s, limit {limit:.2f}s, previous {base:.2f}s] {name}: {summary}", flush=True)
            slower = baseline is not None and best > base * RATIO + SLACK
            if name not in limits or (best <= limit and not slower):
                break
        failures = []
        if name not in limits:
            failures.append("**no limit**: set one in budget-limits.tsv from a MEASURE=5 run on the CI runner")
        elif best > limit:
            failures.append(f"**over the limit** (best of {attempt})")
        if slower:
            failures.append(f"**over {RATIO}× the previous release** (best of {attempt})")
        ok &= not failures
        shown = f"{limits[name]:.2f}" if name in limits else "-"
        previous = f"{base:.2f} | {best / base:.2f}" if baseline else "- | -"
        rows.append(f"| `{name}` | {best:.2f} | {shown} | {previous} | {'; '.join(failures) or 'ok'} |")
    return rows, ok


def measure(bin_: str, commands: dict[str, list[str]], limits: dict[str, float], runs: int) -> list[str]:
    times: dict[str, list[float]] = {name: [] for name in commands}
    for round_ in range(1, runs + 1):
        for name, args in commands.items():
            elapsed, summary = run(bin_, args)
            times[name].append(elapsed)
            print(f"[{elapsed:.2f}s] run {round_}/{runs} {name}: {summary}", flush=True)
    rows = [
        f"| command | median of {runs} | min | max | limit | {HEADROOM}× median |",
        "|---|---|---|---|---|---|",
    ]
    column = []
    for name, ts in times.items():
        median = statistics.median(ts)
        limit = f"{limits[name]:.2f}" if name in limits else "-"
        rows.append(f"| `{name}` | {median:.2f} | {min(ts):.2f} | {max(ts):.2f} | {limit} | {suggest(median):.2f} |")
        column.append(f"{name}\t{suggest(median):.2f}")
    return [*rows, "", "```", *column, "```"]


def cpu_model() -> str:
    if platform.system() == "Darwin":
        out = subprocess.run(["sysctl", "-n", "machdep.cpu.brand_string"], capture_output=True, text=True)
        return out.stdout.strip() or platform.machine()
    try:
        for line in pathlib.Path("/proc/cpuinfo").read_text().splitlines():
            if line.startswith("model name"):
                return line.split(":", 1)[1].strip()
    except OSError:
        pass
    return platform.machine()


def time_budget(bin_: str, site: pathlib.Path) -> None:
    artifact = os.environ.get("ARTIFACT") or default_artifact()
    runs = int(os.environ.get("MEASURE") or 0)
    limits = read_limits(pathlib.Path(__file__).with_name("budget-limits.tsv"), artifact)
    commands = {name: [a.format(site=site) for a in args] for name, args in COMMANDS.items()}
    version = subprocess.run([bin_, "--version"], capture_output=True, text=True, check=True).stdout.strip()
    title = f"### {version}, {artifact}" + (f", median of {runs}" if runs else "")
    baseline = os.environ.get("BASELINE") or None
    previous = ""
    if baseline:
        out = subprocess.run([baseline, "--version"], capture_output=True, text=True, check=True).stdout.strip()
        previous = f"Previous release: {out}. "
    machine = f"{previous}CPU: {cpu_model()}, {os.cpu_count()} threads."
    print(title, machine, sep="\n", flush=True)
    if runs:
        rows, ok = measure(bin_, commands, limits, runs), True
    else:
        rows, ok = check(bin_, commands, limits, baseline)
    report = "\n".join([title, "", machine, "", *rows, ""])
    print(report)
    if summary := os.environ.get("GITHUB_STEP_SUMMARY"):
        with open(summary, "a") as f:
            f.write(report + "\n")
    if not ok:
        sys.exit(f"{artifact}: over or missing time limits")


def main() -> None:
    if sys.argv[1] == "--time":
        time_budget(sys.argv[2], pathlib.Path(sys.argv[3]))
    else:
        write_site(pathlib.Path(sys.argv[1]), pathlib.Path(sys.argv[2]))


main()
