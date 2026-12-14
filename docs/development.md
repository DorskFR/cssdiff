# Development

```sh
cargo test                     # integration tests drive the binary on generated sites
cargo clippy --all-targets -- -D warnings
cargo build --release
```

The toolchain is pinned in `rust-toolchain.toml`.

## Layout

| Path | Content |
|---|---|
| `src/page.rs` | Loads a page into Blitz, resolves it at a viewport, walks elements and pseudo-elements |
| `src/fonts.rs` | Font context for `--font-dir` |
| `src/lines.rs` | Every laid-out line: text, width, slack, break reason, owning elements |
| `src/layout.rs` | `cssdiff layout` text rules, width ranges and baseline |
| `src/geometry.rs` | `cssdiff layout` box rules: every element's box, visibility and clipping at one width |
| `src/config.rs` | `--config` file: parsing, validation with key paths, selector checks |
| `src/constraints.rs` | `--config` rules: action rows, repeated actions, insets, single-line text, unique text |
| `src/baseline.rs` | `--baseline`: fingerprints, measures, run options, refusing growth |
| `src/checks.rs` | `cssdiff layout` accessibility rules: contrast, sticky space, focus visibility and obscuring, input zoom, zoom blocking, hover-only content |
| `src/a11y.rs` | `cssdiff a11y`: roles, accessible names (accname 1.2, HTML-AAM), states, the tree, ARIA validity, page structure, reading order |
| `src/content.rs` | Content stresses: long, pseudo-localised, CJK and numeric text, missing media, 0/1/20 repeated items |
| `src/emulate.rs` | CSS rewrites for what Blitz cannot evaluate: touch media features, `:focus-visible`, `:focus-within` |
| `src/tokens.rs` | `cssdiff tokens`: value census, near-duplicates, scale resolved through a probe page |
| `src/net.rs` | Serves `file://` URLs from the site directory, strips `--base` |
| `src/property.rs` | Compared properties: every physical longhand, logical ones dropped |
| `src/diff.rs` | Pairs elements by structural path, compares values, memoizes per shared `ComputedValues` |
| `src/report.rs` | Groups identical changes across viewports, text and JSON output |
| `examples/dump.rs` | Dumps every computed value of a site as JSON, for engine comparisons |
| `examples/lines.rs` | Dumps every block's line breaks at every width, for engine comparisons |
| `examples/boxes.rs` | Dumps every element's border box at every width, for engine comparisons |
| `examples/contrast.rs` | Dumps every visible text element's contrast ratio per theme, for engine comparisons |
| `tests/fixtures/fonts` | DejaVu Sans, Latin subset (Bitstream Vera license); Noto Sans CJK KR and JP subsets (SIL OFL) |
| `tests/fixtures/constraints` | Album pages and their `--config`, from the tsumikit floor fixtures |
| `bench/` | Validation against Chrome and timing ([benchmark.md](benchmark.md)) |
| `bench/a11y/` | Accessible-name cases, checked against Chrome's accessibility tree |
| `bench/budget.sh` | Every `layout` condition on a generated 30-page site, failing over a time budget (CI) |

## Demo GIF

`docs/demo/` holds three fake versions of a two-page site: `main`, `refactor` (same styles, rewritten CSS and renamed classes) and `broken` (moved breakpoint, lost border color). The GIF is rendered from [demo.tape](demo.tape):

```sh
cargo build --release --target x86_64-unknown-linux-musl
docker run --rm -v "$PWD:/vhs" ghcr.io/charmbracelet/vhs docs/demo.tape
```

## Benchmark

Requires Node and a Chromium headless shell (`npx playwright install chromium-headless-shell`, or `CHROME=/path/to/chrome`).

```sh
cargo build --release
(cd bench && npm ci)
python3 bench/mutate.py SITE_DIR bench/work 24 7      # 24 seeded CSS edits
bench/run.sh SITE_DIR /base-path                      # Chrome vs cssdiff per edit
```

`run.sh` dumps Chrome's `getComputedStyle()` for the unmodified site twice to measure Chrome's own run-to-run noise, then for each edit runs both engines and writes `bench/work/results.tsv`. Engine agreement on the unmodified site:

```sh
cargo run --release --example dump -- SITE_DIR /base-path 375x812,768x1024,1440x900 > bench/work/cssdiff.json
python3 bench/agreement.py bench/work/chrome-base.json bench/work/cssdiff.json
```

### Line breaks

Requires Node (`cd bench && npm ci`), a Chromium headless shell and `uvx` (the script subsets Noto Sans CJK with fontTools).

```sh
bench/lines.sh                  # every 8px from 320 to 1440 on bench/lines/
bench/lines.sh 320..1440:1      # every width
```

### Out-of-flow boxes, ellipses, scrolling and rows

Requires Node (`cd bench && npm ci`) and a Chromium headless shell. Checks `single-line`, `tap-target` and `row-mismatch` on [`tests/fixtures/flow/`](../tests/fixtures/flow) against what Chrome draws: text rows without positioned badges, text cut with or without an ellipsis, hit areas under scrolling and `pointer-events: none`, controls laid out by one box, composite controls as one box (the last argument adds the config's `composites` selector).

```sh
mkdir -p bench/work/flow/fonts && cp tests/fixtures/flow/*.html bench/work/flow/ && cp tests/fixtures/fonts/DejaVuSans-Latin.ttf bench/work/flow/fonts/
node bench/chrome-flow.mjs bench/work/flow 390x844 "nav a, nav button" bench/work/chrome-flow.json .chips
cargo run --release -- layout --json --config tests/fixtures/flow/single-line.json \
  --rule single-line,row-mismatch,tap-target -v 390x844 bench/work/flow > bench/work/flow.json
python3 -I bench/flow-check.py bench/work/chrome-flow.json bench/work/flow.json
```

### Element boxes

Requires Node (`cd bench && npm ci`) and a Chromium headless shell.

```sh
bench/boxes.sh SITE_DIR /base-path 320..1440:64          # boxes, Chrome vs cssdiff
cargo run --release -- layout -b /base-path --widths 320..1440:64 --json bench/work/boxes > bench/work/layout.json
python3 -I bench/geometry-check.py bench/work/chrome-boxes.json bench/work/layout.json
```
