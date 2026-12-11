#!/usr/bin/env bash
# Compare cssdiff's element boxes with Chrome's getBoundingClientRect().
# usage: bench/boxes.sh SITE_DIR BASE [MIN..MAX:STEP]
# Both engines get the same font: a copy of the site forces DejaVu Sans on
# every element (FONT=path overrides it).
set -euo pipefail
cd "$(dirname "$0")"
src=$(realpath "$1") base=$2 widths=${3:-320..1440:16}
height=900
font=${FONT:-/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf}
site=work/boxes
rm -rf -- "$site"
mkdir -p work
cp -r "$src" "$site"
cp "$font" "$site/bench-font.ttf"
python3 -I - "$site" "$base" <<'EOF'
import pathlib, sys
site, base = pathlib.Path(sys.argv[1]), sys.argv[2]
style = ('<style>@font-face{font-family:BenchFont;src:url("%s/bench-font.ttf")}'
         '*,::before,::after{font-family:BenchFont!important}</style>' % base)
for page in site.rglob("*.html"):
    html = page.read_text()
    page.write_text(html.replace("</head>", style + "</head>", 1))
EOF
cargo run -q --release --example boxes -- "$site" "$base" "$widths" "$height" > work/cssdiff-boxes.json
node chrome-boxes.mjs "$site" "$base" "$widths" "$height" work/chrome-boxes.json
python3 -I boxes-agreement.py work/chrome-boxes.json work/cssdiff-boxes.json
