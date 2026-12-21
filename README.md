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
cssdiff layout --widths 320..1440 dist        # bad wraps, overlaps, clipped text, small or misaligned boxes
cssdiff layout --config constraints.json dist # the site's own rules: action rows, insets, single-line labels
cssdiff tokens --scale site dist              # spacing, type and colour values off the design scale
```

## Install

```sh
curl -fsSL -o cssdiff https://github.com/DorskFR/cssdiff/releases/latest/download/cssdiff-x86_64-linux-gnu
chmod +x cssdiff
```

| [Release](https://github.com/DorskFR/cssdiff/releases) binary | For |
|---|---|
| `cssdiff-x86_64-linux-gnu`, `cssdiff-aarch64-linux-gnu` | Linux with glibc 2.28 or newer (Debian 10, Ubuntu 20.04, RHEL 8, Amazon Linux 2023 and later). Pick this one. |
| `cssdiff-x86_64-linux-musl`, `cssdiff-aarch64-linux-musl` | Alpine and other systems without glibc. Static, but slower: musl's allocator does not scale across threads (the 141-width sweep is 2.7 times slower on a CI runner, 5 to 8 times on 10 threads). |
| `cssdiff-darwin-arm64` | macOS on Apple silicon |

`cssdiff-linux-amd64` and `cssdiff-linux-arm64` are copies of the glibc builds (up to 0.20.0 they were copies of the musl builds). `SHA256SUMS` lists every binary. Container image: `ghcr.io/dorskfr/cssdiff` (glibc, distroless). Timings per binary: [benchmark.md](docs/benchmark.md#release-binaries).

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

A page that cannot be read or fetched, or that loads none of the stylesheets it links, is an error entry in the report (`errors` in JSON). Every other page is still reported, and the run exits `2`.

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

`--routes` takes `/path` values or a file of routes, one per line. A route is a path on the server: one that starts with `//` or holds a scheme is rejected. A server given with a path, `http://localhost:3001/app/`, prefixes every route: `/about` fetches `/app/about`. An HTTP status change counts as a difference. `url()` values on the server itself are compared by path.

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

## Check layout

`cssdiff layout` checks one version of a site and reports text that wraps or overflows badly, and boxes that overlap, are cut off, too small or misaligned:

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
1 page(s) × 1121 viewport(s): 11 error(s), 0 warning(s), 22 uncertain, 0 unverified, 0 skipped, 0 partially checked, 0 fixed; 1121 layouts in 125ms
```

| Rule | Reports | Severity |
|---|---|---|
| `mid-word` | a word split between two letters across two lines, including a Korean word broken between two syllables (`word-break: keep-all` prevents it). A break after a `/` or other punctuation, at a `<wbr>`, or inside a token holding digits (a hash, an id, a number) splits no word | error |
| `overflow` | a line wider than its box, or a box past the viewport's right edge; a line cut by an `overflow: hidden` box is left to `clipped` | error |
| `control-wrap` | a `button`, `summary`, `label`, `[role=button]` or `[role=tab]` whose own text wraps; blocks nested inside it and controls as wide as their container are exempt | error |
| `line-start-punct` | a line starting with closing punctuation (`! ? : ; » 。 」`…) | error |
| `link-split` | a link whose text spans two lines | warning |
| `orphan` | a last line holding one word of at most `--orphan-chars` (10) characters | warning |
| `fr-space` | French text (`lang="fr"`) with a breakable space before `: ; ! ? »` or after `«`, where Chrome can break the line; outside `pre` and `code` | error |
| `overlap` | text, controls, pictures or panels (boxes with a background, border or shadow) drawn over one another; `position: absolute` and `fixed` boxes and `inert` subtrees are left out | error |
| `clipped` | text cut off by an `overflow: hidden` or `clip` box, unless the box has `text-overflow: ellipsis`, `clip` or `clip-path`, or is 2 px or smaller (visually hidden text). Text in a scroller (`overflow: auto | scroll`) is not cut by a clip outside the scroller on the axis it scrolls: it scrolls into view | error |
| `tap-target` | a link, button, input, `summary` or `[role=button]`… smaller than `--tap-size` (24 px) whose circle of that size touches another target (WCAG 2.5.8); links inside a sentence, elements with `pointer-events: none` (set or inherited) and `inert` subtrees are exempt. Its size is its hit area: the border box and its `::before`/`::after` boxes that take pointer events (a transparent hit slab), cut by `overflow: hidden` ancestors. Two targets whose hit areas overlap fail as `hit area overlaps`: a touch there is ambiguous; a part scrolled out of its scroll container takes no touch. Between 24 px and a larger `--tap-size` (44 px with `--device mobile`) it is a warning: WCAG 2.5.5 and platform guidelines, not 2.5.8 | error |
| `row-mismatch` | controls side by side (at most 32 px apart) in one row with different heights or text baselines. One row: siblings of one box, through wrappers holding nothing else, so a sidebar item and a button in the main column are not compared. The baseline is the control's own text: an absolutely positioned badge is left out. A composite control (`[role=radiogroup]`, `listbox`, `toolbar`, `tablist`, `group`, or the config's `composites`) is one box towards its neighbours: its own box when it has a background, border or shadow, else the box around its controls (chips at the start of a stretched row are not beside a button at its end); its members are compared with each other only. A control inside another one belongs to it: a close button in a tab is not compared with the next tab, and controls inside a borderless input's field (its nearest box with a background, border or shadow) are not compared with the input | error |
| `near-align` | text or panels stacked in one column (block flow, a flex column or a grid, not boxes from different rows) whose left or right edges are 0.5 to `--align-tolerance` (4) px apart | warning |
| `uneven-gap` | three or more adjacent siblings with the same tag and class where one spacing differs from the others | warning |
| `asym-padding` | a control whose left and right, or top and bottom, padding differ (a `select`'s arrow side is exempt) | warning |
| `group-spacing` | a heading, `legend`, `dt` or `label` closer to the content above it than to the content it introduces | warning |
| `line-length` | a paragraph of three or more lines averaging over `--max-line-chars` (80) characters per line (CJK characters count double) | warning |
| `contrast` | text under 4.5:1 against its background, or 3:1 when large (24 px, or 18.66 px bold), WCAG 1.4.3; disabled controls are exempt; text over a gradient is checked against every colour it can paint (its stops and the mixes between them, over the layers beneath): an error when it fails against all of them, `unverified` when it fails against some; `unverified` over a background image, over positioned content (text in an absolutely positioned box is measured when nothing but its ancestors' backgrounds is under its glyphs, like the rows of a virtual list; never in a `fixed` box or across a scroll container, which content scrolls under), under a blend mode or filter, or with a `text-shadow`, each with its `reason` | error |
| `hover-only` | content that `:hover` shows and neither `:focus`, `:focus-visible` nor `:focus-within` shows: out of reach of keyboards and touch screens | warning |
| `sticky-space` | fixed and sticky bars across at least half the width that cover over `--sticky-max` (25) % of the viewport height together; translations are applied, so a drawer translated wholly off-screen is not a bar, nor is a full-height `position: fixed` app shell whose content scrolls inside it (`overflow-y: auto | scroll` on it or a descendant); `unverified` when only bars with other transforms (rotate, scale) cross the line. Popups and modals are not bars: `<dialog>`, `[aria-modal=true]`, `[popover]`, `role=listbox\|menu`, the popup an `aria-expanded=true` control points at, inert or `aria-hidden` panels | warning |
| `zoom-blocked` | a `<meta name=viewport>` with `user-scalable=no` or `maximum-scale` under 2 | error |
| `input-zoom` | with `--device mobile`: a text field, `select` or `textarea` under 16 px, which iOS Safari zooms into on focus | warning |
| `focus-visible` | each focusable element focused alone, as Tab does (`:focus` and `:focus-visible` on it, `:focus-within` on its ancestors): nothing on the page changes its look (WCAG F78). A ring drawn by a container (`:focus-within`), a sibling (`input:focus + label`) or a `::before`/`::after` counts. An outline under 3:1 against its background is a warning; a change cssdiff cannot judge (a shadow, an underline, a new pseudo-element) is `unverified`. Chrome's own focus ring counts as visible | error |
| `focus-obscured` | a fixed or sticky bar at the top or bottom edge taller than a focusable control, with no `scroll-padding` keeping scrolled-to controls out from under it (WCAG F110, C43); `scroll-padding` resolves `var()`, `calc()`, `min()`, `max()`, `clamp()`, percentages and viewport units; `unverified` when a value cannot be resolved (an undefined variable, `env()`) | warning |
| `action-rows` | with `--config`: a group with more rows made only of controls than its `max` | error |
| `repeated-action` | with `--config`: controls with the same accessible name and target repeated in one group, per-item copies (one Play per track) exempt | error |
| `inset` | with `--config`: padding, border and margin stacked from a scope down to its content above a `max` or under a `min` | error |
| `single-line` | with `--config`: text declared single-line that wraps onto a second row (a label and its count chip side by side are one row), is clipped, spills out of its box or runs into an icon; an ellipsis only where the role allows truncation | error |
| `unique-text` | with `--config`: the same text shown twice by elements declared unique, like a header title repeating the `h1` | error |
| `container-query` | an element styled by an `@container` rule cssdiff cannot evaluate (`style()` or `scroll-state()` queries, `cq*` or `ex`/`ch` units, `calc()`, a list of conditions), by queries that did not settle after 16 layouts, or a content-sized container holding bare text; the `reason` says which | unverified |

`cssdiff layout --list-rules` prints each rule with the document it implements (WCAG, CSS, JLReq, the W3C ACT rules, WebKit), or `heuristic` for the typographic and spacing rules no standard defines.

```console
$ cssdiff layout -v 390x844,1280x800 settings.html
settings.html
  html > body > div.toolbar > button.primary[2]
    error     row-mismatch     "height differs from html > body > div.toolbar > button"  390–1280px  (-4.0px)
  html > body > nav.icons > a
    error     tap-target       "smaller than 24px"  390–1280px  (-8.0px)
  html > body > h2
    warning   group-spacing    "closer to html > body > p than to html > body > div.card[2]"  390–1280px  (-4.8px)
  html > body > div.card.billing[3]
    warning   near-align       "left edge not aligned with html > body > div.card[2]"  390–1280px  (-2.0px)
  html > body > div.plan[4]
    error     clipped          "cut off by html > body > div.plan[4]"  390–1280px  (-44.8px)
  …
1 page(s) × 2 viewport(s): 4 error(s), 3 warning(s), 0 uncertain, 0 unverified, 0 skipped, 0 partially checked, 0 fixed; 6 layouts in 4ms
```

Box rules skip table contents, whose boxes the layout engine places differently from Chrome. Agreement of element boxes and findings with Chrome: [docs/benchmark.md](docs/benchmark.md#element-boxes).

Each finding lists the widths where it happens and its margin: how far the text overflowed, how far the pushed word was from fitting, by how much boxes overlap or differ. Besides `error` and `warning`, a finding can be:

- `uncertain`: it depends on text metrics and is within `--tolerance` (2 px) of not happening; another engine's font rounding can decide either way.
- `unverified`: cssdiff sees the condition but cannot measure it, like text over a background image. Check it by hand.

Only errors fail the run (exit `1`). In JSON, each finding carries the `source` of its rule.

Text nobody can see is not checked: cut away by an `overflow: hidden` box (a closed drawer), by `clip` or `clip-path` (visually hidden text), or moved left of the page by `text-indent`.

The layout engine breaks lines greedily. Blocks with `text-wrap: balance`, `text-wrap: pretty` or `hyphens: auto` are laid out that way and are `partially checked`: every rule whose verdict does not depend on which break opportunities are taken runs on them (an unbreakable run wider than the box, a word split by `overflow-wrap`, clipping and overlap of the lines' extent, a label that wraps at all, `fr-space`, `contrast`, `tap-target`), while `orphan`, `link-split`, `line-length` and the `--lines` diff do not. A line starting with punctuation is `uncertain` there, since Chrome may not break before it, and so are overflow, mid-word breaks and clipping under `hyphens: auto`, which hyphenation may avoid. A `line-clamp` block is checked on the lines it shows; the clipped rest is intended. Blocks next to inputs with `field-sizing: content` are `skipped`: no rule checks them. In JSON, each page lists its `skipped` and `partial` blocks, each partial one with the rules it was `unchecked` by.

### Themes, states, stress and phones

Each condition is another style and layout pass at every viewport, and findings carry the condition they appeared under:

```console
$ cssdiff layout --theme dark --stress text-spacing,text-200 --device mobile dist/
settings/index.html
  html > body > header.top
    warning    sticky-space     "fixed and sticky bars cover over 25% of the viewport height"  844px  (-22.5px)
  html > body > main > nav.tabs
    error      contrast         "1.05:1, needs 4.5:1 (#f3f4f6 on #f9fafb)" [dark]  390–844px
  html > body > main > p.hint
    error      contrast         "1.94:1, needs 4.5:1 (#4b5563 on #1f2937)" [dark]  390–844px
  html > body > main > div.plan > span.tag
    error      clipped          "cut off by html > body > main > div.plan > span.tag" [text-200]  390–844px  (-5.3px)
  …
1 page(s) × 2 viewport(s): 4 error(s), 1 warning(s), 0 uncertain, 0 unverified, 0 skipped, 0 partially checked, 0 fixed; 8 layouts in 3ms
```

| Option | Checks | Source |
|---|---|---|
| `--theme dark` | `contrast` (with the forced states), `focus-visible` and `focus-obscured` with `prefers-color-scheme: dark` | WCAG 1.4.3, 2.4.7, 2.4.11 |
| `--theme NAME:ATTR=VALUE` | the same rules with an attribute set on `<html>`, for themes a script switches: `dark:data-theme=dark`, `hc:class=high-contrast` (classes are added) | WCAG 1.4.3, 2.4.7, 2.4.11 |
| `--state hover,focus,active` | contrast with `:hover` or `:active` forced on every element, and with each focusable element focused alone; `hover,focus` by default, `none` to skip. With `--theme`, rechecked in every theme too (`dark :hover`) | WCAG 1.4.3 |
| `--stress text-spacing` | lost content (`overflow`, `overlap`, `clipped`) with line height 1.5, letter spacing 0.12em, word spacing 0.16em and 2em after paragraphs, as user-agent `!important` | [WCAG 1.4.12](https://www.w3.org/WAI/WCAG22/Understanding/text-spacing.html) |
| `--stress text-200` | lost content with every font size doubled, fixed pixel sizes included | [WCAG 1.4.4](https://www.w3.org/WAI/WCAG22/Understanding/resize-text.html) |
| `--stress long` | lost content with short texts (titles, labels, buttons, cells) lengthened to 100 characters | |
| `--stress pseudo` | lost content with text pseudo-localised: accented, bracketed and grown by the translation ratios IBM measured (up to 10 characters: ×3, 11–20: ×2, … over 70: ×1.3) | [W3C i18n](https://www.w3.org/International/articles/article-text-size.en), [Android pseudolocales](https://developer.android.com/guide/topics/resources/pseudolocales) |
| `--stress cjk` | lost content with Japanese text and no spaces, half as many characters; needs a CJK font (`--font-dir`), warns otherwise | |
| `--stress numbers` | lost content with every number grown to `9,876,543,210` | |
| `--stress no-media` | lost content with pictures missing their source (`src`, `srcset`, `poster`) | |
| `--stress none`, `one`, `many` | lost content with repeated content (list items, table rows, adjacent siblings sharing a tag and class) emptied, cut to one, or grown to 20 | |
| `--device mobile` | the page as a touch phone sees it: `(pointer: coarse)`, `(any-pointer: coarse)`, `(hover: none)` and `(any-hover: none)` match, their `fine` and `hover` forms do not, so coarse-pointer hit slabs apply; 390x844 and 844x390 viewports; 44 px tap targets ([Apple HIG](https://developer.apple.com/design/human-interface-guidelines/buttons), [WCAG 2.5.5](https://www.w3.org/WAI/WCAG22/Understanding/target-size-enhanced.html)); `input-zoom` | [Media Queries 4](https://www.w3.org/TR/mediaqueries-4/#mf-interaction) |

Content stresses (`long`, `pseudo`, `cjk`, `numbers`, `no-media`, `none`, `one`, `many`) rewrite a fresh copy of the page: designs made with convenient fixture data meet inconvenient data. A stress only reports content that the page loses because of it; what is already lost without it is reported once, without a condition. A theme or state only reports contrast failures, and a theme only focus findings, that differ from the page as served, and a state under a theme only those that differ from the theme alone. A theme no stylesheet reacts to (no `prefers-color-scheme`, `color-scheme` or `light-dark()`; no selector on the attribute or class) is skipped with a warning, and states are skipped when no selector uses them.

Cost: the summary counts the style and layout passes (`layouts`). The page as served takes one per viewport, `hover-only` one or two more, each theme and stress one more, and `:hover` and `:active` one more per theme. Focus is judged with style passes only, one per focusable element, which the count leaves out. The 29-page cctui documentation site at three viewports takes 0.4 s with the defaults and 1.1 s with a dark theme and both text stresses ([docs/benchmark.md](docs/benchmark.md#speed-in-0110)). Run sweeps like `--widths 320..1440` without conditions on every change, and conditions at a few viewports.

### Constraints from a config file

`--config FILE` checks the rules a design system or an app declares about its own components, at every viewport and stress: how many rows of actions a group may hold, which actions may not repeat, how much padding may stack up from a container to its content, which labels must stay on one line (and which may truncate), which texts must not repeat. Schema and semantics: [docs/config.md](docs/config.md); a complete file: [examples/constraints.json](examples/constraints.json).

```console
$ cssdiff layout --config constraints.json --stress long album.html
album.html
  html > body > header > span
    error      single-line      "wraps onto 4 lines" [long]  375px
    error      single-line      "wraps onto 2 lines" [long]  768px
  html > body > main
    error      action-rows      "4 rows of actions, max 2"  375–1440px
  html > body > main > h1
    error      unique-text      "same text as html > body > header > span"  375–1440px
  …
1 page(s) × 3 viewport(s): 15 error(s), 0 warning(s), 2 uncertain, 0 unverified, 0 skipped, 0 partially checked, 0 fixed; 6 layouts in 5ms
```

The page and its file are the test fixtures `tests/fixtures/constraints/album-bad-equal.html` and `album.json`.

In JSON, these findings also carry the `role` (the entry's `name`), the `selector`, and the `measured` value against the `allowed` one. An unknown key or a selector that does not parse is an error naming its path (`constraints.action-rows[0].maxx`), exit `2`.

### Contrast coverage

`--json` reports how much text `contrast` measured, per page, theme and viewport class (`compact`, `medium`, `expanded`): text checked, labels of buttons, button inputs, `summary` and `[role=button]` included, verified (passed or failed), skipped (hidden, off-screen, disabled or transparent text, which WCAG 1.4.3 does not cover), and unverified by reason (`background-image`, `gradient`, `positioned-overlap`, `text-shadow`, `blend`, `unresolved`). `--require-contrast-coverage PCT` fails the run when less than `PCT` percent of the text was verified on any of them, and prints the coverage. Text reviewed by hand, like a title over a photo with a scrim, is listed in the config's `contrast-exceptions` with a reason and counts as verified by exception: [docs/config.md](docs/config.md#contrast-coverage).

### Baselines

To adopt it on a site with existing findings, record them and fail only on new or worse ones:

```sh
cssdiff layout --widths 320..1440 --write-baseline layout-baseline.json dist/
cssdiff layout --widths 320..1440 --baseline layout-baseline.json dist/
cssdiff layout --widths 320..1440 --baseline layout-baseline.json --baseline-write dist/   # after fixes
```

A baseline only shrinks:

- A finding is known by its page, rule, element, subject and condition, not by its pixels. Its measure is recorded too (pixels cut or overflowed, the contrast missing, rows or repeats over the limit): a known finding that gets worse fails again, listed as `worse`; one that gets better is listed as `improved`, and the ones gone as `fixed`.
- The file records what the run checked: rules, `--fail-on`, themes, states, stresses, device, viewports and config constraints. A run checking less exits `2`, naming what it drops: fewer findings because fewer were looked for is not progress.
- `--baseline-write` rewrites the file after a run against it, and `--write-baseline` onto an existing file does the same: refused (exit `2`, the file left as it is) when the run has a new or worse finding or checks less, so only fixed findings and better measures leave it. There is no option to grow it: a new finding is fixed, not recorded.

An element is known by its anchor, a selector from its nearest element with an `id` or test id (`data-testid`, `data-test-id`, `data-test`, `data-cy`, `data-qa`): tag, classes and `role` of each step, and `:nth-of-type()` on a sibling sharing them with an earlier one, e.g. `div#app > ul.list > li:nth-of-type(3) > a`. An edit elsewhere in the page leaves it unchanged; moving the element makes it a new finding. Each finding's `anchor` and `fingerprint` (its subject without the measure, quoted elements as anchors) are in the JSON.

Scoped-style hashes change whenever a component's CSS does, so anchors and subjects leave them out:

| Pattern | Scoping | Example | Becomes |
|---|---|---|---|
| `svelte-#` | Svelte | `div.card.svelte-1n46o8q` | `div.card` |
| `astro-#` | Astro, class strategy | `h1.astro-j7pv25f6` | `h1` |
| `data-astro-cid-#` | Astro, attribute strategy | `[data-astro-cid-j7pv25f6]` | removed |
| `data-v-#` | Vue | `[data-v-7ba5bd90]` | removed |
| `_*_#` | CSS modules, Vite | `div._card_1lqx6_1` | `div.card` |
| `*_*__#` | CSS modules, css-loader and Next.js | `a.Button_primary__3xQ7v` | `a.Button_primary` |

`#` is the hash, `*` a part that is kept; a pattern without `*` removes the whole name, one starting with `data-` matches attribute names. `--hash-class 'css-#'` (`layout`, `a11y`, repeatable) adds patterns, recorded in the baseline file so later runs apply them without the option.

JSON lists the `new`, `worse`, `improved` and `fixed` findings under `baseline`. A baseline written by 0.13 or earlier still loads, matched by key only, with a warning until it is rewritten. One with `version` below 3 knows findings by structural path: it still loads, its subjects stripped of hashes, with a note to rewrite it with `--baseline-write`, which keys them by anchor.

Agreement with Chrome's line breaks: [docs/benchmark.md](docs/benchmark.md#line-breaks).

## Check accessibility

`cssdiff a11y` reports what a screen reader announces wrong, from the DOM and computed styles: what CSS hides (`display: none`, `visibility: hidden`) is left out, generated `::before` and `::after` content counts, as in a browser.

```console
$ cssdiff a11y -v 800x600 bench/a11y/
names.html
  html > body > main > button
    error      no-name          "button with no accessible name"  800px
  …
  html > body > main > a[2]
    error      no-name          "link with no accessible name"  800px
  html > body > main > a[2] > img
    error      img-alt          "no alt attribute"  800px
  …
1 page(s) × 1 viewport(s): 34 error(s), 0 warning(s), 0 uncertain, 0 unverified, 0 skipped, 0 partially checked, 0 fixed; 1 layouts in 2ms
```

| Rule | Reports | Severity | Source |
|---|---|---|---|
| `no-name` | a link, button, form field, `role` widget, image, `iframe`, meter or dialog without an accessible name, computed per [accname 1.2](https://www.w3.org/TR/accname-1.2/) and [HTML-AAM](https://www.w3.org/TR/html-aam-1.0/) | error | WCAG 4.1.2 |
| `img-alt` | an `<img>` with no `alt` attribute (`alt=""` marks a decorative image) | error | WCAG 1.1.1 |
| `label-in-name` | a control named by `aria-label` or `aria-labelledby` whose name does not contain its visible label | error | WCAG F96 |
| `aria-ref` | `aria-labelledby`, `aria-describedby`, `aria-controls`… or `<label for>` pointing at a missing id, a shared id, or (`for`) something other than a form control | error | WAI-ARIA 1.2 |
| `aria-role` | an unknown role, a role without its required state (`checkbox` without `aria-checked`), or outside its required parent (`tab` outside `tablist`, `li` outside a list) | error | WAI-ARIA 1.2 |
| `aria-hidden-focus` | focusable content inside `aria-hidden="true"` | error | [ARIA in HTML](https://www.w3.org/TR/html-aria/#docconformance) |
| `nested-interactive` | interactive content inside a link or button | error | WHATWG HTML |
| `page-lang` | `<html>` without `lang` | error | WCAG H57 |
| `page-title` | no `<title>` | error | WCAG H25 |
| `heading-order` | a heading more than one level below the previous one | warning | WCAG G141 |
| `landmarks` | no `main` landmark, or several | warning | WCAG ARIA11 |
| `tabindex` | a positive `tabindex` | warning | WCAG F44 |
| `reading-order` | a flex or grid container whose `order`, `*-reverse` or grid placement shows its content in another order than the DOM, which screen readers and the Tab key follow. Not always wrong: check it reads in order | unverified | WCAG C27 |

`--tree` prints the accessibility tree instead, as a screen reader lists it: each element with a role, its accessible name and its states, generic containers flattened away.

```console
$ cssdiff a11y --tree -v 800x600 bench/a11y/
names.html (800x600)
  main ""
    button ""
    …
    iframe "Frame"
    progressbar ""
    meter ""
    group ""
      button "" (collapsed)
```

`cssdiff --a11y before/ after/` compares the trees of two versions with the computed styles, element by element: a role, name or state that changed is reported like a property, so a lost label or a heading turned into a `div` shows up next to a lost border colour.

```console
$ cssdiff --a11y -p color before/ after/
index.html
  html > body > main > button.icon
    a11y name: Close → (none)  (all viewports)
  html > body > main > input#c
    a11y states: not checked → checked  (all viewports)
```

It takes `--rule`, `--ignore-rule`, `--fail-on`, `--list-rules`, `--device`, `--viewport`, `--baseline` and `--json` like `layout`, and runs in 0.07 s on the 29-page cctui documentation. Names agree with Chrome's accessibility tree: [docs/benchmark.md](docs/benchmark.md#accessible-names).

## Choosing blocking rules

`--fail-on` picks the rules whose errors fail the run (exit `1`) in `layout` and `a11y`. Errors of the other rules are still printed, and the summary counts them as non-blocking: `2 error(s) (1 non-blocking)`. A finding ignored by `--baseline` is neither.

`--list-rules` shows how often each rule agrees with Chrome (the `CHROME` column, measured in [docs/benchmark.md](docs/benchmark.md)), or `-` when it was not benchmarked. The rules that report errors and were benchmarked make a starting set:

```sh
cssdiff layout --fail-on mid-word,control-wrap,line-start-punct,fr-space,row-mismatch,contrast dist/
cssdiff a11y --fail-on no-name,img-alt dist/
```

Add the other rules once their findings on your own pages have proven right. Warnings never fail the run, `--fail-on` or not.

## Check design values

`cssdiff tokens` lists the values a site renders, per category, with how many elements use each: spacing (margins, paddings, gaps), font sizes, line heights, weights and families, text, background and border colours, border widths, corner radii and shadows. Only values that show count: text styles on elements holding text, backgrounds that are not transparent, borders that are drawn. Values a little apart from a more common one are reported as near-duplicates: lengths within 1 px and 10%, colours closer than 0.02 in OKLab.

`--scale` turns it into a check: values off the scale are errors and fail the run.

```console
$ cssdiff tokens -v 390x844 -c spacing,background --top 3 --scale scale.json settings.html
spacing (6 values)
  16px                              6 elements    1 pages  e.g. settings.html html > body
  2px                               3 elements    1 pages  e.g. settings.html html > body > nav.icons > a
  8px                               3 elements    1 pages  e.g. settings.html html > body > div.toolbar
  … 3 more
background (2 values)
  rgb(239, 239, 239)                2 elements    1 pages  e.g. settings.html html > body > div.toolbar > button
  rgb(244, 244, 244)                2 elements    1 pages  e.g. settings.html html > body > div.card[2]
error     spacing      2px (3 elements): off the scale  e.g. settings.html html > body > nav.icons > a
error     spacing      12px (2 elements): off the scale  e.g. settings.html html > body > div.card[2]
error     spacing      10px (1 elements): off the scale  e.g. settings.html html > body > div.toolbar > button.primary[2]
error     background   rgb(239, 239, 239) (2 elements): off the scale  e.g. settings.html html > body > div.toolbar > button
warning   background   rgb(244, 244, 244) (2 elements): near-duplicate of rgb(239, 239, 239)  e.g. settings.html html > body > div.card[2]
1 page(s) × 1 viewport(s): 4 value(s) off the scale, 1 near-duplicate(s), 0 fixed in 5ms
```

The scale is a JSON file of CSS values per category. Values are resolved by the same engine at the site's root font size, so `rem`, `calc()` and keywords compare with what the page computes. `0` and transparent colours are always allowed, and a negative margin matches its absolute value:

```json
{
  "spacing": ["4px", "0.5rem", "1rem", "calc(1rem + 8px)"],
  "font-size": ["14px", "1rem", "1.25rem"],
  "font-weight": [400, 600],
  "color": ["#1f2328", "#57606a"],
  "radius": ["4px", "8px", "9999px"]
}
```

Categories: `spacing`, `font-size`, `line-height`, `font-weight`, `font-family`, `color`, `background`, `border-color`, `border-width`, `radius`, `shadow`. Only categories in the file are checked. `--scale site` uses the custom properties the site defines on `:root` instead, checked for spacing, font sizes, colours, radii and shadows. A variable written with `currentColor` (`--glow: 0 0 6px currentColor`) takes the colour of the element using it: a shadow matches it when it is the same shadow in that element's `color`. Colours compare by value: a colour that computes to another colour space (`color(srgb-linear 1 1 1)` from relative colour syntax) is on the scale when it rounds to the same 8-bit sRGB as a scale colour. Fluid values (`vw`, `clamp()`) compute to a different length at each viewport and are off any fixed scale. `--baseline` and `--write-baseline` work as for `layout`.

A gate that already runs `layout` can take the census in the same pass instead of loading every page again. `layout --tokens-out FILE` writes the values its pages render at each of its viewports; `tokens --census FILE` reports on them without loading a page:

```sh
cssdiff layout --json --device mobile --tokens-out phone.census dist/phone
cssdiff layout --json --widths 320..1440:160 --tokens-out desktop.census dist/desktop
cssdiff tokens --json --scale site --census phone.census,desktop.census
```

The report is byte for byte what `tokens --device D -v VIEWPORTS` prints on the same pages, D and VIEWPORTS being the layout run's; `tokens` loads no `--font-dir`, so fallback fonts that resize a query container can change what a container query applies. `--scale`, `--category`, `--top` and the baselines work as usual. Several files merge in the order given, their viewports listed once; a page in two files is refused (exit 2), so give pages that two runs share to one of them only.

## Fonts

Line breaks depend on the fonts. cssdiff loads the fonts a page declares with `@font-face` (TTF, OTF, WOFF, WOFF2) and never reads the system's fonts, so results are the same on every machine. Text whose font is missing is reported in a warning and only checked for contrast, which needs no glyphs: a `<button>` keeps the browser's `system-ui` unless the site sets `font: inherit`. A text input gets Chrome's `13.33px Arial`: a site font named `Arial`, `Liberation Sans` or `Arimo` (same metrics) sizes it as in Chrome, else it falls back to `system-ui`. `--font-dir DIR` supplies fallback fonts, for a site relying on system fonts or for scripts its fonts do not cover:

```sh
cssdiff layout --font-dir /usr/share/fonts/opentype/noto dist/
```

## Configuration

| Option | Default | Effect |
|---|---|---|
| `-v, --viewport` | `375x812,768x1024,1440x900` | Viewports compared |
| `-b, --base` | none | URL path prefix the site is served under, stripped from root-relative links: `docs`, `/docs/` and `/docs` are the same; a scheme, `?` or `#` is rejected |
| `-r, --routes` | none | Routes fetched from two `http://` servers |
| `--timeout` | `30` | Seconds allowed per HTTP request |
| `-p, --property` / `-i, --ignore` | all 249 physical longhands | Properties compared |
| `-m, --mode` | `computed` | `computed` or `used` values |
| `--hover`, `--focus`, `--active` | off | Also compare with that state forced on every element |
| `--lines` | off | Also compare where text wraps |
| `--font-dir` | none | Fallback fonts (repeatable) |
| `-j, --jobs` | CPU count | Pages processed in parallel |
| `layout --tap-size` | `24` | Smallest target width and height, px |
| `layout --align-tolerance` | `4` | Largest edge offset `near-align` reports, px |
| `layout --max-line-chars` | `80` | Longest average paragraph line, characters |
| `layout --config` | none | JSON file of the site's own constraints ([docs/config.md](docs/config.md)) |
| `layout --require-contrast-coverage` | none | Smallest share of text `contrast` must verify, percent |
| `--baseline`, `--baseline-write`, `--write-baseline` | none | Known findings, and rewriting them without growth (`layout`, `a11y`, `tokens`) |
| `layout`, `a11y --fail-on` | every rule | Rules whose errors fail the run; the others' are reported only |
| `layout`, `a11y --hash-class` | Svelte, Astro, Vue, CSS modules | Hashed class and `data-` attribute names left out of baseline keys |
| `tokens -c, --category` | all | Categories listed |
| `tokens --scale` | none | JSON scale file, or `site` |
| `tokens --top` | `12` | Values listed per category (`0`: all) |
| `tokens --device` | `desktop` | `mobile` styles pages for a touch phone, as `layout --device` |
| `layout --tokens-out` | none | Also write the tokens census of the checked pages to this file |
| `tokens --census` | none | Report on census files instead of loading pages |

The full list is in `cssdiff --help`.

## How it works

Each page is decoded by its BOM, then its `<meta charset>`, else as UTF-8, the same on disk and over HTTP, and parsed into Blitz's headless DOM. `<link>` and `@import` load from disk. Stylo computes the cascade per viewport: specificity, `!important`, `@layer`, `@media`, `@supports`, custom properties, inheritance, `::before` and `::after`. Elements pair by structural path (`/html[1]/body[1]/main[1]`), not class names, so renamed classes with unchanged styles produce no diff.

Container queries (`@container`, named or not, `width`, `height`, `inline-size`, `block-size`, `aspect-ratio`, `orientation`, ranges, `and`/`or`/`not`, `px`/`em`/`rem`/viewport units) are evaluated against each container's laid-out content box, then the page is laid out again until no query changes, as in Chrome: nested containers settle one level per layout. Containers get layout containment, and one whose size would come from its content (a flex or grid item, a float, `inline-block`, every `container-type: size`) is sized as if empty, as size containment sizes it. Container-relative lengths (`cqw`, `cqh`, `cqi`, `cqb`, `cqmin`, `cqmax`) in property values and `style=""` attributes resolve against the nearest query container with that axis, else the small viewport, as in Chrome: `font-size: 28cqw` in a 120px container is 33.6px, large text for `contrast`. In a custom property (`--art-h: 50cqi`) they resolve where the property is used, not where it is declared, and `cqi`/`cqb` follow the writing mode of the element using them. Both `layout` and the diff see the result.

On 24 random CSS edits to a real 28-page site, cssdiff found all 549 non-layout computed-style changes Chrome's `getComputedStyle()` found, and none it did not, in 0.42 s per comparison against 71 s per version for Chrome: [docs/benchmark.md](docs/benchmark.md).

## Limitations

- No JavaScript runs. Client-rendered pages need a pre-rendered build or a server render.
- Servers are fetched over `http://` only, without compression.
- A site directory literally named `layout` must be passed as `./layout`.
- `--hover`, `--focus` and `--active` in the diff, and `:hover` and `:active` in `layout`, force the state on every element at once: `:not(:hover)` never matches, and competing state rules on nested elements can mask each other. `:focus-visible` and `:focus-within` match wherever `:focus` does.
- `layout` judges focus without relayout: a focus style that moves or resizes things is judged with the unfocused boxes, and content that only focus reveals is not checked for contrast.
- Values follow Firefox's engine; a feature Stylo lacks is invisible on both sides.
- Layout never uses system fonts: text without a loaded `@font-face` font or `--font-dir` has no width, so `--mode used` sizes that depend on it differ from a browser.
- `text-wrap: balance|pretty`, `hyphens: auto`, `line-clamp` and `field-sizing: content` are not implemented: `layout` checks the first three greedily, without the rules that depend on where lines break, and skips text next to the last. A `line-clamp` box is as tall as all its lines, so what follows it sits lower than in Chrome.
- SVG `<text>` is not laid out: `layout` does not check it.
- Chrome can start a line with `:` or `!` that follows a normal space; the layout engine never breaks there, so `line-start-punct` cannot see it. `fr-space` reports those spaces in French text.
- Container queries the engine cannot evaluate (style and scroll-state queries, container-relative and font-metric units in the query) never apply: `layout` reports the elements they style as `unverified` (`container-query`) and warns. A custom property holding container units resolves where it is used only when it, or a custom property referencing it, is declared in the same stylesheet. A size-contained container's computed `width`, `box-sizing` and `flex` read as the pinned size it is laid out at, and `contain` reads `layout`.
- `:lang()` matches like Chrome's for a single range (`:lang(ko)`). Lists and quoted ranges never match, as in Chrome, and `layout` warns about them.
- Box positions follow the layout engine: table cells and rows, inline `<svg>` sized only by `viewBox`, and `select` elements left `inline-block` are placed or sized differently from Chrome. Box rules skip table contents.
- An inline element's box (`span`, `a` in text) is as tall as its line in cssdiff, and as its font's ascent and descent in Chrome.

## Development

```sh
git clone https://github.com/DorskFR/cssdiff && cd cssdiff
cargo test
```

## License

[MIT](LICENSE)
