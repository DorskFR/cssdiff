# Layout constraints: `cssdiff layout --config`

A design system or an app declares rules about its own components in a JSON file, and `cssdiff layout --config FILE` reports where rendered pages break them, at every viewport and under every `--stress`, like the built-in rules.

```sh
cssdiff layout --config constraints.json --widths 320..1440 --stress long,cjk dist/
```

A complete file: [examples/constraints.json](../examples/constraints.json).

## File

```json
{
  "constraints": {
    "action-rows": [{ "name": "album actions", "scope": "main", "max": 2 }],
    "repeated-actions": [{ "scope": "main", "max": 1 }],
    "insets": [{ "selector": "main > *", "min": 16, "max": 24 }],
    "single-line": [{ "scope": "nav", "selector": "a" }],
    "unique-text": [{ "selector": "header .title, h1" }],
    "contrast-exceptions": [{ "selector": ".hero h2", "reason": "scrim reviewed" }],
    "composites": [{ "selector": ".chip-field" }]
  }
}
```

Every key is optional except where marked required. A key the schema does not list, a value of the wrong type or a selector that does not parse is an error naming its path, and the run exits `2`:

```console
$ cssdiff layout --config constraints.json dist/
cssdiff: config constraints.json: constraints.action-rows[0].maxx: unknown key (expected one of: name, scope, max, controls, ignore)
```

Each constraint is a list of entries. Keys shared by every entry:

| Key | Default | Meaning |
|---|---|---|
| `name` | none | The role's name, reported as `role` in findings |
| `scope` | `html` | CSS selector of the elements the entry applies inside; each match is checked on its own |

Selectors are CSS selectors as Stylo parses them, `:has()` included. Hidden elements (`display: none`, `visibility: hidden`, transparent, smaller than 1 px) are not checked.

## Constraints

### `action-rows`: rule `action-rows`

| Key | | Meaning |
|---|---|---|
| `max` | required | Most rows made only of controls inside each `scope` match |
| `controls` | links, buttons, form fields, widget roles | Selector of what counts as a control |
| `ignore` | none | Selector of subtrees left out: neither their controls nor their text count |

Controls are the elements `controls` matches (by default links, buttons, form fields and elements with a widget `role`), outermost only, outside `ignore`. Controls whose boxes share at least half their height form a row. A control positioned (`absolute` or `fixed`, itself or an ancestor) entirely over a painted box or picture outside its own ancestors, like a play button on cover art, belongs to that box and forms no row. A row is made only of controls when no text or picture outside a control sits beside it: a track list with a title and a button per row has no action row. The finding is on the scope element: `"4 rows of actions, max 2"`, at the widths where rows exceed `max` (a toolbar wrapping on narrow screens adds rows).

A rail of card links and a nav list are not page actions. Count only button-likes and leave navigation out:

```json
{ "name": "page actions", "scope": "main", "max": 2,
  "controls": "button, [role=button]",
  "ignore": "nav, [role=navigation], [role=menu], [role=tablist]" }
```

### `repeated-actions`: rule `repeated-action`

| Key | | Meaning |
|---|---|---|
| `max` | `1` | Most controls with the same action inside each `scope` match |
| `item` | `li, tr, [role=row], [role=listitem]` | Selector of the items that each carry their own copy of an action |

Two controls do the same action when they have the same accessible name ([accname 1.2](https://www.w3.org/TR/accname-1.2/)), the same target (`data-target`, `aria-controls`, `href`, `formaction` or `value`, the first set) and sit in the same `item`, or in none. Ten "Play" buttons in one group fail; one "Play" per track row passes; so do controls hidden at this viewport, like a responsive copy. Finding: `"\"Play\" 10 times, max 1"` on the scope element.

### `insets`: rule `inset`

| Key | | Meaning |
|---|---|---|
| `selector` | required | The content whose inset is measured |
| `min`, `max` | one required | Bounds in px |
| `sides` | `["left", "right"]` | Sides measured |

The inset of an element is the sum of the padding, border and margin of every box from the nearest `scope` ancestor down to it: the scope's own padding and border, every box between, and the element's own padding, border and margin. `auto` margins (centring) do not count. Four nested 16 px paddings inside a 16 px gutter add up to 80 px: over a `max` of 24. Elements with no `scope` ancestor are not checked. Finding: `"left inset 80px, max 24px"` on the element.

### `single-line`: rule `single-line`

| Key | | Meaning |
|---|---|---|
| `selector` | required | Elements whose text must stay on one line |
| `truncate` | `false` | An ellipsis (`text-overflow`) or a `clip`/`clip-path` may cut the text |
| `icon` | `svg, img, [role=img]` | Icons the text must not run into |

The text of a matching element, nested spans included, fails when it:

- wraps: `"wraps onto 3 lines"`, counting visual rows: text of separate boxes side by side, like a label and its count chip, is one row when their glyphs overlap vertically by half the shorter;
- is cut by an `overflow: hidden | clip` box, itself, an ancestor or the child holding the text: `"clipped by …"`; with an ellipsis or a clip and without `truncate`: `"truncated by …"`;
- spills out of its own box, as `white-space: nowrap` text in a shrunk flex item does: `"spills out of its box"`;
- covers an icon inside the element's parent: `"overlaps …"`.

Text in an absolutely or fixed positioned box inside the element, like a count badge on an icon, is not the element's line: it neither adds a row nor spills.

Single-line text is checked under every `--stress`, like `overflow`, `overlap` and `clipped`: `--stress long` and `--stress cjk` show labels that only fit with their fixture text. With `truncate`, an ellipsis passes; text cut without one still fails.

### `unique-text`: rule `unique-text`

| Key | | Meaning |
|---|---|---|
| `selector` | required | Elements whose text must not repeat inside each `scope` match |

Two matching elements showing the same text fail, like a header title that repeats the page's `h1`. The later element gets the finding: `"same text as html > body > header > span"`. When matches nest with the same text (`header, header span`), the innermost counts.

### `contrast-exceptions`

| Key | | Meaning |
|---|---|---|
| `selector` | required | Elements, and the text inside them, reviewed as legible by hand |
| `reason` | required | Why: kept in the coverage report |

Text that `contrast` reports `unverified` (over an image, a gradient, positioned content…) inside a matching element is verified by exception: its `unverified` finding is dropped, and it counts as verified in the coverage, listed with the reason. Text `contrast` can measure is still checked.

### `composites`

| Key | | Meaning |
|---|---|---|
| `selector` | required | Controls made of members, on top of `[role=radiogroup], [role=listbox], [role=toolbar], [role=tablist], [role=group]` |

`row-mismatch` compares a composite control as one box with the controls beside it, and its members only with each other: a segmented control's 28 px segments are not compared with the 36 px button next to the control. Without a background, border or shadow the composite's box is the box around its controls.

## Findings

Constraint findings carry the usual fields, and:

| Field | Meaning |
|---|---|
| `role` | the entry's `name` |
| `selector` | the entry's `selector`, or its `scope` for `action-rows` and `repeated-actions` |
| `measured` | rows, repeats, inset px, lines, or px cut, spilled or overlapped |
| `allowed` | the limit: `max`, `min`, `1` line, `0` px |

They are errors, take `--rule`, `--ignore-rule` and `--fail-on`, and are recorded by `--baseline` like the other rules. Without `--config`, the five rules report nothing.

## Contrast coverage

`--json` reports, per page, theme and viewport class (`compact` under 600 px, `medium` under 840 px, `expanded` from 840 px, as [Material's window size classes](https://m3.material.io/foundations/layout/applying-layout/window-size-classes)), how much text `contrast` measured:

```json
"coverage": [
  {
    "theme": "dark",
    "viewport_class": "compact",
    "checked": 4,
    "verified": 1,
    "passed": 0,
    "failed": 1,
    "unverified": 3,
    "skipped": 2,
    "reasons": { "background-image": 1, "blend": 0, "gradient": 1, "positioned-overlap": 1, "text-shadow": 0, "unresolved": 0 },
    "exceptions": []
  }
]
```

`theme` is `null` for the page as served. An element counts once per row: unverified if it was at any width of the class, else failed if it failed at any. `verified` is `passed + failed + exceptions`, and `checked` is `verified + unverified`. `skipped` counts text WCAG 1.4.3 does not cover, left out of `checked`: hidden (`visibility: hidden`, off-screen, clipped away), disabled (`disabled` controls, `aria-disabled="true"`) or transparent. Each `unverified` contrast finding carries the same `reason`:

| Reason | The text is drawn over |
|---|---|
| `background-image` | a `url()` or other image background |
| `gradient` | a gradient whose colours pass against some and fail against others (stops and 7 mixes per span, composited over the layers beneath; a tile that may leave the box bare adds the colour beneath, a zero-size tile paints nothing), more than 4,096 colour combinations, or a gradient layered with a `url()` image |
| `positioned-overlap` | whatever lies under an `absolute` or `fixed` box with a see-through background |
| `text-shadow` | a `text-shadow`, and the ratio without it fails |
| `blend` | a `mix-blend-mode`, `filter` or `backdrop-filter` on it or an ancestor |
| `unresolved` | something else cssdiff cannot compose |

`--require-contrast-coverage PCT` fails the run (exit `1`) when `verified` is under `PCT` percent of `checked` on any row, and prints one coverage line per row, ending with the skipped count when there is one:

```console
$ cssdiff layout --theme dark --require-contrast-coverage 100 dist/
coverage: index.html compact: 1 of 4 verified (25.0%), unverified: background-image 1, gradient 1, positioned-overlap 1
coverage: index.html [dark] compact: 1 of 4 verified (25.0%), unverified: background-image 1, gradient 1, positioned-overlap 1
contrast coverage under 100%: index.html compact: 25.0%, index.html [dark] compact: 25.0%
```
