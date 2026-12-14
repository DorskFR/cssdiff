#!/usr/bin/env bash
# Every command and condition of cssdiff on a generated 30-page site must finish within its own
# limit in budget-limits.tsv: cssdiff is for every push, so seconds, never minutes.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
bin=${CSSDIFF:-$here/../target/release/cssdiff}
site=$here/work/budget
python3 -I "$here/budget.py" "$site" "$here/../tests/fixtures/fonts"
exec python3 -I "$here/budget.py" --time "$bin" "$site"
