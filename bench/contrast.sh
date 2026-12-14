#!/usr/bin/env bash
# Contrast, Chrome vs cssdiff, on clean sites and on copies with planted
# defects. SITES is a TSV: name, site dir, base path (- for none), themes
# (the first is the default). Steps whose output exists are skipped.
#
# usage: bench/contrast.sh SITES.tsv [WORK_DIR]
# env: CSSDIFF, CONTRAST (examples/contrast binary), FONT_DIR, SEED (7),
#      PAGES (6), PER_PAGE (12), SIZE (1280x800)
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
sites=$1
work=${2:-$here/work/contrast}
bin=${CSSDIFF:-$here/../target/release/cssdiff}
dump=${CONTRAST:-$here/../target/release/examples/contrast}
fonts=${FONT_DIR:-}
size=${SIZE:-1280x800}
seed=${SEED:-7}

chrome() { # site base themes out [state]
  [ -s "$4" ] || node "$here/chrome-contrast.mjs" "$1" "$2" "$size" "$3" "$4" ${5:+"$5"}
}
ours() { # site base themes out
  [ -s "$4" ] || "$dump" "$1" "$2" "$size" "$3" ${fonts:+"$fonts"} > "$4"
}

clean=() broken=() recall=()
while IFS=$'\t' read -r name dir base themes; do
  [ -n "$name" ] && [ "${name:0:1}" != "#" ] || continue
  [ "$base" = - ] && base=
  out=$work/$name
  mkdir -p "$out"
  echo "$name: clean" >&2
  chrome "$dir" "$base" "$themes" "$out/chrome.json"
  ours "$dir" "$base" "$themes" "$out/cssdiff.json"
  b=$out/broken
  if [ ! -s "$b/mutations.json" ]; then
    rm -rf "$b"
    python3 -I "$here/contrast-break.py" "$dir" "$out/chrome.json" "$themes" "$b" \
      --seed "$seed" --pages "${PAGES:-6}" --per-page "${PER_PAGE:-12}" >&2
  fi
  echo "$name: broken" >&2
  default=${themes%%,*}
  chrome "$b/site" "$base" "$themes" "$b/chrome.json"
  chrome "$b/site" "$base" "$default" "$b/chrome-hover.json" hover
  chrome "$b/site" "$base" "$default" "$b/chrome-focus.json" focus
  ours "$b/site" "$base" "$themes" "$b/cssdiff.json"
  if [ ! -s "$b/layout.json" ]; then
    args=(layout "$b/site" --rule contrast --json -v "$size" --state "hover,focus")
    [ -n "$base" ] && args+=(-b "$base")
    [ -n "$fonts" ] && args+=(--font-dir "$fonts")
    [ "$themes" != "$default" ] && args+=(--theme "${themes#*,}")
    "$bin" "${args[@]}" > "$b/layout.json" 2> "$b/layout.err" || [ $? -eq 1 ]
  fi
  clean+=("$name=$out/chrome.json,$out/cssdiff.json")
  broken+=("$name=$b/chrome.json,$b/cssdiff.json")
  recall+=("$name=$b")
done < "$sites"

echo "## Clean corpus"
python3 -I "$here/contrast-check.py" "${clean[@]}"
echo
echo "## Broken corpus, every text element"
python3 -I "$here/contrast-check.py" "${broken[@]}"
echo
echo "## Broken corpus, planted defects"
python3 -I "$here/contrast-recall.py" "${recall[@]}"
