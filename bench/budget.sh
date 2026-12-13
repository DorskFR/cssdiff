#!/usr/bin/env bash
# Every condition of `cssdiff layout` on a generated 30-page site must finish
# within BUDGET seconds: cssdiff is for every push, so seconds, never minutes.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
bin=${CSSDIFF:-$here/../target/release/cssdiff}
budget=${BUDGET:-10}
site=$here/work/budget
python3 -I "$here/budget.py" "$site" "$here/../tests/fixtures/fonts"

run() {
  local start=$EPOCHREALTIME
  "$bin" layout "$site" "$@" --json >/dev/null 2>"$site.err" || [ $? -eq 1 ]
  local elapsed
  elapsed=$(awk -v a="$start" -v b="$EPOCHREALTIME" 'BEGIN { printf "%.2f", b - a }')
  echo "$(tail -1 "$site.err")  [${elapsed}s] $*"
  if awk -v e="$elapsed" -v b="$budget" 'BEGIN { exit !(e > b) }'; then
    echo "over the ${budget}s budget" >&2
    exit 1
  fi
}

run
run --theme dark,night:data-theme=night --state hover,focus,active --stress text-spacing,text-200
run --device mobile --theme dark,night:data-theme=night --state hover,focus,active --stress text-spacing,text-200
