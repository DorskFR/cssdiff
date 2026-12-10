<img src="docs/assets/icon.svg" width="64" height="64" alt="">

# cssdiff

Diff the computed CSS styles of every element of two versions of a site, at every viewport, without a browser.

[![release](https://img.shields.io/github/v/release/DorskFR/cssdiff)](https://github.com/DorskFR/cssdiff/releases)
[![CI](https://github.com/DorskFR/cssdiff/actions/workflows/ci.yml/badge.svg)](https://github.com/DorskFR/cssdiff/actions/workflows/ci.yml)
[![license](https://img.shields.io/github/license/DorskFR/cssdiff)](LICENSE)

![cssdiff finding no change in a CSS refactor, then a moved breakpoint and a lost border color](docs/assets/demo.gif)

Takes two builds of a static site, or two running servers, resolves the full cascade of every page with Firefox's CSS engine ([Stylo](https://github.com/servo/stylo), through [Blitz](https://github.com/DioxusLabs/blitz)) and reports every element whose computed style changed, per viewport. A CSS regression check for CI with no Chromium, no screenshots and no pixel thresholds: one static binary.

```sh
cssdiff main/dist branch/dist                 # every page, three default viewports
cssdiff -v 390x844,1280x800 a.html b.html     # two files, custom viewports
cssdiff -b /docs --json old/ new/             # site served under /docs, JSON report
cssdiff -r routes.txt http://localhost:3001 http://localhost:3002   # server-rendered site
cssdiff layout --widths 320..1440 dist        # text that wraps or overflows badly, at every width
```

## Install

```sh
curl -fsSL -o cssdiff https://github.com/DorskFR/cssdiff/releases/latest/download/cssdiff-linux-amd64
chmod +x cssdiff
```

Binaries for `linux-amd64`, `linux-arm64` and `darwin-arm64` are on the [releases page](https://github.com/DorskFR/cssdiff/releases). Container image: `ghcr.io/dorskfr/cssdiff`.

## Quick start

```console
$ git clone https://github.com/DorskFR/cssdiff && cd cssdiff
$ cssdiff -p grid-template-columns,border-top-color docs/demo/main docs/demo/broken
pricing.html
  html > body > main.content > ul.plans
    grid-template-columns: repeat(3, 1fr) → 1fr  (768x1024)
  html > body > main.content > ul.plans > li.plan.featured[2]
    border-top-color: rgb(11, 95, 255) → rgb(208, 215, 222)  (all viewports)
2 page(s) × 3 viewport(s) × 2 properties, 34 elements: 2 computed-style difference(s) in 5ms
```

Exit status: `0` identical, `1` differences, `2` error.

## Usage

### Gate a pull request

```yaml
- uses: actions/checkout@v6
- uses: actions/checkout@v6
  with: { ref: main, path: base }
- run: npm ci && npm run build && (cd base && npm ci && npm run build)
- run: cssdiff base/dist dist
```

### Compare a server-rendered site

Sites rendered per request (Next.js, Remix, Rails) have no HTML on disk. Run both production servers and pass the routes:

```sh
(cd main && next build && next start -p 3001) &
(cd branch && next build && next start -p 3002) &
cssdiff --routes /,/pricing,/blog/hello http://localhost:3001 http://localhost:3002
```

`--routes` takes `/path` values or a file of routes, one per line. An HTTP status change counts as a difference. `url()` values on the server itself are compared by path.

### Compare layout values too

```sh
cssdiff --mode used before/ after/
```

`--mode used` returns what `getComputedStyle()` returns: `width`, `height`, margins, padding and insets as laid-out pixels.

### Compare line breaks

```sh
cssdiff --lines before/ after/
```

`--lines` also reports text that wraps differently, e.g. `lines: 2 lines: "crypto : | simplifiés" → 3 lines: …`. It needs the site's fonts: see [Fonts](#fonts).

### Check interaction states

```sh
cssdiff --hover --focus --active before/ after/
```

Each flag adds a pass with that state forced on every element at once. Changes that appear only in that pass are reported as `:hover only` (`1440x900:hover` in JSON).

## Check text layout

`cssdiff layout` checks one version of a site and reports text that wraps or overflows badly:

```console
$ cssdiff layout --widths 320..1440 --rule overflow,mid-word site/fr.html
fr.html
  html > body > main > h1
    error     overflow         "investisseurs"  320–353px  (-23.9px)
    uncertain overflow         "investisseurs"  354–355px  (-1.9px)
  html > body > main > nav.tabs > a[2]
    error     overflow         "Transactions"  320–470px  (-36.9px)
    uncertain overflow         "Transactions"  471–478px, 480px  (-1.9px)
  …
1 page(s) × 1121 viewport(s): 11 error(s), 0 warning(s), 22 uncertain, 0 skipped, 0 fixed in 125ms
```

| Rule | Reports | Severity |
|---|---|---|
| `mid-word` | a word split across two lines | error |
| `overflow` | a line wider than its box, or a box past the viewport's right edge | error |
| `control-wrap` | a `button`, `summary`, `label`, `[role=button]` or `[role=tab]` whose text wraps | error |
| `line-start-punct` | a line starting with closing punctuation (`! ? : ; » 。 」`…) | error |
| `link-split` | a link whose text spans two lines | warning |
| `orphan` | a last line holding one word of at most `--orphan-chars` (10) characters | warning |
| `fr-space` | French text (`lang="fr"`) with a breakable space before `: ; ! ? »` or after `«`, where Chrome can break the line; outside `pre` and `code` | error |

Each finding lists the widths where it happens and, for layout rules, its margin: how far the text overflowed, or how far the pushed word was from fitting. A finding within `--tolerance` (2 px) of not happening is `uncertain`: another engine's font rounding can decide either way. Only errors fail the run (exit `1`).

Blocks styled with `text-wrap: balance`, `text-wrap: pretty` or `hyphens: auto` are listed as `skipped`: the layout engine does not implement them.

To adopt it on a site with existing findings, record them and fail only on new ones:

```sh
cssdiff layout --widths 320..1440 --write-baseline layout-baseline.json dist/
cssdiff layout --widths 320..1440 --baseline layout-baseline.json dist/
```

Agreement with Chrome's line breaks: [docs/benchmark.md](docs/benchmark.md#line-breaks).

## Fonts

Line breaks depend on the fonts. cssdiff loads the fonts a page declares with `@font-face` (TTF, OTF, WOFF, WOFF2) and never reads the system's fonts, so results are the same on every machine. Text whose font is missing is reported in a warning and not checked. `--font-dir DIR` supplies fallback fonts, for a site relying on system fonts or for scripts its fonts do not cover:

```sh
cssdiff layout --font-dir /usr/share/fonts/opentype/noto dist/
```

## Configuration

| Option | Default | Effect |
|---|---|---|
| `-v, --viewport` | `375x812,768x1024,1440x900` | Viewports compared |
| `-b, --base` | none | URL prefix stripped from root-relative links |
| `-r, --routes` | none | Routes fetched from two `http://` servers |
| `--timeout` | `30` | Seconds allowed per HTTP request |
| `-p, --property` / `-i, --ignore` | all 249 physical longhands | Properties compared |
| `-m, --mode` | `computed` | `computed` or `used` values |
| `--hover`, `--focus`, `--active` | off | Also compare with that state forced on every element |
| `--lines` | off | Also compare where text wraps |
| `--font-dir` | none | Fallback fonts (repeatable) |
| `-j, --jobs` | CPU count | Pages processed in parallel |

The full list is in `cssdiff --help`.

## How it works

Each page is parsed into Blitz's headless DOM. `<link>` and `@import` load from disk. Stylo computes the cascade per viewport: specificity, `!important`, `@layer`, `@media`, `@supports`, custom properties, inheritance, `::before` and `::after`. Elements pair by structural path (`/html[1]/body[1]/main[1]`), not class names, so renamed classes with unchanged styles produce no diff.

On 24 random CSS edits to a real 28-page site, cssdiff found all 549 non-layout computed-style changes Chrome's `getComputedStyle()` found, and none it did not, in 0.42 s per comparison against 71 s per version for Chrome: [docs/benchmark.md](docs/benchmark.md).

## Limitations

- No JavaScript runs. Client-rendered pages need a pre-rendered build or a server render.
- Servers are fetched over `http://` only, without compression.
- A site directory literally named `layout` must be passed as `./layout`.
- States are forced on every element at once: `:not(:hover)` never matches, and competing state rules on nested elements can mask each other.
- `:focus-visible` and `:focus-within` never match.
- Values follow Firefox's engine; a feature Stylo lacks is invisible on both sides.
- Layout never uses system fonts: text without a loaded `@font-face` font or `--font-dir` has no width, so `--mode used` sizes that depend on it differ from a browser.
- `text-wrap: balance|pretty` and `hyphens: auto` are not implemented: `layout` skips those blocks.
- Chrome can start a line with `:` or `!` that follows a normal space; the layout engine never breaks there, so `line-start-punct` cannot see it. `fr-space` reports those spaces in French text.
- `:lang()` matches like Chrome's for a single range (`:lang(ko)`). Lists and quoted ranges never match, as in Chrome, and `layout` warns about them.

## Development

```sh
git clone https://github.com/DorskFR/cssdiff && cd cssdiff
cargo test
```

## License

[MIT](LICENSE)
