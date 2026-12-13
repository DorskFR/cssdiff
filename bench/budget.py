"""Writes a deterministic 30-page site that exercises every condition of `cssdiff layout`."""

import pathlib
import random
import shutil
import sys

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


def main() -> None:
    out = pathlib.Path(sys.argv[1])
    fonts = pathlib.Path(sys.argv[2])
    shutil.rmtree(out, ignore_errors=True)
    (out / "fonts").mkdir(parents=True)
    shutil.copy(fonts / "DejaVuSans-Latin.ttf", out / "fonts")
    (out / "site.css").write_text(CSS)
    rng = random.Random(7)
    for i in range(30):
        (out / f"p{i}.html").write_text(page(rng, i))


main()
