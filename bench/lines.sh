#!/usr/bin/env bash
# Compare cssdiff's line breaks with Chrome's on the bench/lines corpus.
# usage: bench/lines.sh [MIN..MAX:STEP]
# NOTO_CJK=path overrides the Noto Sans CJK collection subset for ko/ja.
set -euo pipefail
cd "$(dirname "$0")"
widths=${1:-320..1440:8}
height=900
noto=${NOTO_CJK:-/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc}
site=work/lines
rm -rf -- "$site"
mkdir -p "$site/fonts"
cp lines/*.html lines/style.css "$site/"
cp ../tests/fixtures/fonts/DejaVuSans-Latin.woff2 "$site/fonts/latin.woff2"
# @font-face cannot pick a face out of a collection, so extract one (subset to the corpus text).
cat lines/ko.html lines/ja.html > work/cjk-text.txt
uvx --from 'fonttools==4.60.1' pyftsubset "$noto" --font-number=0 \
  --text-file=work/cjk-text.txt --output-file="$site/fonts/cjk.otf"

cargo run -q --release --example lines -- "$site" "$widths" "$height" > work/cssdiff-lines.json
node chrome-lines.mjs "$site" "$widths" "$height" work/chrome-lines.json
python3 -I lines-agreement.py work/chrome-lines.json work/cssdiff-lines.json
