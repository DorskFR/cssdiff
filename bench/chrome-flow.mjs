// What Chrome draws for the facts `single-line`, `tap-target` and `row-mismatch`
// judge, per page: {page: {lines, hits, controls}}.
//   lines: for each <selector> element, the rows of its own text (text inside an
//     absolutely or fixed positioned box is left out), how far its visible text
//     reaches past its box, and whether an overflow: hidden | clip box cut the
//     text with or without an ellipsis (scrolled text is reachable, not cut).
//   hits: each target's hit area, sampled with elementFromPoint, every other
//     target taking no pointer events: scrolled and clipped parts take none.
//   controls: each <button>'s and composite control's box (a composite without
//     a background, border or shadow is the box around its buttons, inputs and
//     selects), the composite it is a member of, the top of its first own text
//     line and, up its ancestors, whether each box is positioned, its parent's
//     only in-flow child, and laid out side by side by its parent (row flex,
//     grid, inline-level).
// Keys are cssdiff's structural paths (/html[1]/body[1]/...).
//
// Composites: cssdiff's default roles, plus <composite-selector> when given.
//
// usage: node chrome-flow.mjs <site-dir> <width>x<height> <selector> <out.json> [composite-selector]
import { createServer } from "node:http";
import { readFile, readdir, writeFile } from "node:fs/promises";
import { existsSync, readdirSync } from "node:fs";
import { extname, join, relative } from "node:path";
import { homedir } from "node:os";
import { chromium } from "playwright-core";

const [site, sizeArg, selector, out, extraComposite] = process.argv.slice(2);
const composite = ["[role=radiogroup], [role=listbox], [role=toolbar], [role=tablist], [role=group]", extraComposite]
  .filter(Boolean)
  .join(", ");
const [width, height] = sizeArg.split("x").map(Number);

async function htmlFiles(dir) {
  const found = [];
  for (const e of await readdir(dir, { withFileTypes: true })) {
    const p = join(dir, e.name);
    if (e.isDirectory()) found.push(...(await htmlFiles(p)));
    else if (extname(p) === ".html") found.push(relative(site, p));
  }
  return found.sort();
}

function chromePath() {
  if (process.env.CHROME) return process.env.CHROME;
  const root = join(homedir(), ".cache/ms-playwright");
  const found = readdirSync(root)
    .filter((d) => d.startsWith("chromium_headless_shell-"))
    .sort((a, b) => Number(a.split("-")[1]) - Number(b.split("-")[1]))
    .map((d) => join(root, d, "chrome-headless-shell-linux64/chrome-headless-shell"))
    .filter(existsSync)
    .at(-1);
  if (!found) throw new Error("no chromium headless shell found, set CHROME");
  return found;
}

const types = { ".html": "text/html; charset=utf-8", ".ttf": "font/ttf", ".woff2": "font/woff2", ".css": "text/css" };
const server = createServer(async (req, res) => {
  const path = decodeURIComponent(new URL(req.url, "http://x").pathname);
  try {
    const body = await readFile(join(site, path));
    res.writeHead(200, { "content-type": types[extname(path)] ?? "application/octet-stream" }).end(body);
  } catch {
    res.writeHead(404).end();
  }
});
await new Promise((r) => server.listen(0, "127.0.0.1", r));
const origin = `http://127.0.0.1:${server.address().port}`;
const browser = await chromium.launch({
  executablePath: chromePath(),
  args: ["--hide-scrollbars", "--font-render-hinting=none"],
});
const tab = await (await browser.newContext({ viewport: { width, height } })).newPage();

function probe([selector, composite]) {
  const key = (el) => {
    const parts = [];
    for (let e = el; e && e.nodeType === 1; e = e.parentElement) {
      let i = 1;
      for (let s = e.previousElementSibling; s; s = s.previousElementSibling) if (s.localName === e.localName) i++;
      parts.unshift(`${e.localName}[${i}]`);
    }
    return "/" + parts.join("/");
  };
  const positioned = (e) => ["absolute", "fixed"].includes(getComputedStyle(e).position);
  const outOfFlow = (node, outer) => {
    for (let e = node.parentElement; e && e !== outer; e = e.parentElement) if (positioned(e)) return true;
    return false;
  };
  const range = document.createRange();
  const ownText = (el) => {
    const found = [];
    const walker = document.createTreeWalker(el, NodeFilter.SHOW_TEXT);
    for (let t; (t = walker.nextNode()); ) {
      if (!t.data.trim() || outOfFlow(t, el)) continue;
      range.selectNodeContents(t);
      for (const r of range.getClientRects()) if (r.width > 0.5) found.push({ node: t, r });
    }
    return found;
  };
  const clipBox = (e) => {
    const s = getComputedStyle(e);
    const cuts = (o) => o === "hidden" || o === "clip";
    if (!cuts(s.overflowX) && !cuts(s.overflowY)) return null;
    if (e === document.documentElement || e === document.body) return null;
    const b = e.getBoundingClientRect();
    const x = b.left + e.clientLeft, y = b.top + e.clientTop;
    return {
      e,
      x: cuts(s.overflowX) ? x : -1e7,
      right: cuts(s.overflowX) ? x + e.clientWidth : 1e7,
      y: cuts(s.overflowY) ? y : -1e7,
      bottom: cuts(s.overflowY) ? y + e.clientHeight : 1e7,
      ellipsis: s.textOverflow === "ellipsis",
    };
  };

  const lines = {};
  for (const el of document.querySelectorAll(selector)) {
    const text = ownText(el);
    if (!text.length) continue;
    const mids = text.map(({ r }) => r).sort((a, b) => a.top + a.height / 2 - (b.top + b.height / 2));
    let rows = 0, last = null;
    for (const r of mids) {
      const mid = r.top + r.height / 2;
      if (!last || Math.abs(mid - (last.top + last.height / 2)) > Math.min(r.height, last.height) / 2) rows++;
      last = r;
    }
    const box = el.getBoundingClientRect();
    let spill = 0, cut = null;
    for (const { node, r } of text) {
      let [x0, x1] = [r.left, r.right];
      for (let e = node.parentElement; e; e = e.parentElement) {
        const c = clipBox(e);
        if (!c) continue;
        const past = Math.max(c.x - r.left, r.right - c.right, c.y - r.top, r.bottom - c.bottom);
        if (past > 0.5 && (!cut || past > cut.past)) cut = { past, ellipsis: c.ellipsis || false, by: key(c.e) };
        [x0, x1] = [Math.max(x0, c.x), Math.min(x1, c.right)];
      }
      if (x1 > x0) spill = Math.max(spill, box.left - x0, x1 - box.right);
    }
    lines[key(el)] = { rows, spill, cut };
  }

  const targets = [...document.querySelectorAll("a[href], button, input, select, textarea, summary, [role=button]")].filter(
    (e) => e.getBoundingClientRect().width > 0,
  );
  const style = document.createElement("style");
  style.textContent = "[data-probe-off], [data-probe-off]::before, [data-probe-off]::after { pointer-events: none !important; }";
  document.head.append(style);
  const hits = {};
  for (const t of targets) {
    for (const u of targets) if (u !== t) u.setAttribute("data-probe-off", "");
    const r = t.getBoundingClientRect();
    let [x0, y0, x1, y1] = [Infinity, Infinity, -Infinity, -Infinity];
    for (let y = Math.floor(r.top - 40); y <= r.bottom + 40; y++) {
      for (let x = Math.floor(r.left - 40); x <= r.right + 40; x++) {
        const e = document.elementFromPoint(x + 0.5, y + 0.5);
        if (e && t.contains(e)) [x0, y0, x1, y1] = [Math.min(x0, x), Math.min(y0, y), Math.max(x1, x + 1), Math.max(y1, y + 1)];
      }
    }
    for (const u of targets) u.removeAttribute("data-probe-off");
    if (x1 > x0) hits[key(t)] = [x0, y0, x1 - x0, y1 - y0];
  }
  style.remove();

  const inFlowChildren = (e) => [...e.children].filter((c) => getComputedStyle(c).display !== "none" && !positioned(c)).length;
  const sideBySide = (parent, child) => {
    const s = getComputedStyle(parent);
    if (["flex", "inline-flex"].includes(s.display)) return s.flexDirection.startsWith("row");
    if (["grid", "inline-grid", "contents"].includes(s.display)) return true;
    return getComputedStyle(child).display.startsWith("inline");
  };
  const chain = (e) => {
    const steps = [];
    for (let p = e.parentElement; p; e = p, p = p.parentElement)
      steps.push({ key: key(e), parent: key(p), positioned: positioned(e), wrapper: inFlowChildren(p) === 1, side: sideBySide(p, e) });
    return steps;
  };
  const panel = (e) => {
    const s = getComputedStyle(e);
    const side = ["Top", "Right", "Bottom", "Left"];
    return (
      !/^rgba\(.*, 0\)$|^transparent$/.test(s.backgroundColor) ||
      s.backgroundImage !== "none" ||
      s.boxShadow !== "none" ||
      side.some((d) => !["none", "hidden"].includes(s[`border${d}Style`]) && parseFloat(s[`border${d}Width`]) > 0)
    );
  };
  const memberBox = (g) => {
    const rs = [...g.querySelectorAll("button, input, select")]
      .filter((m) => m.parentElement.closest(composite) === g)
      .map((m) => m.getBoundingClientRect())
      .filter((r) => r.width >= 1);
    if (!rs.length) return null;
    const [l, t] = [Math.min(...rs.map((r) => r.left)), Math.min(...rs.map((r) => r.top))];
    return { left: l, top: t, width: Math.max(...rs.map((r) => r.right)) - l, height: Math.max(...rs.map((r) => r.bottom)) - t };
  };
  const controls = {};
  for (const b of document.querySelectorAll(`button, ${composite}`)) {
    const r = b.matches(composite) && !panel(b) ? memberBox(b) : b.getBoundingClientRect();
    if (!r || r.width < 1) continue;
    const first = ownText(b).map(({ r }) => r).sort((x, y) => x.top - y.top)[0];
    const group = b.parentElement?.closest(composite);
    controls[key(b)] = {
      box: [r.left, r.top, r.width, r.height],
      text: first ? first.top : null,
      chain: chain(b),
      group: group ? key(group) : null,
    };
  }
  return { lines, hits, controls };
}

const result = {};
for (const file of await htmlFiles(site)) {
  await tab.goto(`${origin}/${file}`, { waitUntil: "load" });
  await tab.evaluate(() => document.fonts.ready);
  result[file] = await tab.evaluate(probe, [selector, composite]);
}
await browser.close();
server.close();
await writeFile(out, JSON.stringify(result));
