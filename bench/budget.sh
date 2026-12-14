#!/usr/bin/env bash
# Every command and condition of cssdiff on a generated 30-page site must
# finish within BUDGET seconds: cssdiff is for every push, so seconds, never minutes.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
bin=${CSSDIFF:-$here/../target/release/cssdiff}
budget=${BUDGET:-3}
site=$here/work/budget
python3 -I "$here/budget.py" "$site" "$here/../tests/fixtures/fonts"

run() {
  local start=$EPOCHREALTIME
  "$bin" "$@" >/dev/null 2>"$site.err" || [ $? -eq 1 ]
  local elapsed
  elapsed=$(awk -v a="$start" -v b="$EPOCHREALTIME" 'BEGIN { printf "%.2f", b - a }')
  echo "$(tail -1 "$site.err")  [${elapsed}s] $*"
  if awk -v e="$elapsed" -v b="$budget" 'BEGIN { exit !(e > b) }'; then
    echo "over the ${budget}s budget" >&2
    exit 1
  fi
}

themes=dark,night:data-theme=night
states=hover,focus,active
run layout "$site" --json
run layout "$site" --json --theme $themes --state $states --stress text-spacing,text-200
run layout "$site" --json --device mobile --theme $themes --state $states --stress text-spacing,text-200
run layout "$site" --json --stress long,pseudo,numbers,no-media,none,one,many
run a11y "$site" --json
run a11y "$site" --json --tree
run "$site" "$site" --a11y --focus --hover
