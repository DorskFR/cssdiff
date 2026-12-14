// Overflow and mid-word breaks, Chrome vs cssdiff, per text block and width,
// grouped by the block's `text-wrap-style`: cssdiff lays out `balance` and
// `pretty` greedily, which must not change either verdict. Chrome: a line's
// glyphs past the content box's right edge (overflow), a line break between
// two letters (mid-word), not at a <wbr> and not inside a run of letters and
// digits holding a digit (a hash, an id, a number). cssdiff: its `overflow` and `mid-word` findings in a
// `layout --json` report run on the same site and widths. A case is left out
// when either side is within the 2 px tolerance of the other verdict.
//
// usage: node chrome-wrap.mjs <site-dir> <min..max:step> <height> <cssdiff.json>
import { createServer } from "node:http";
import { readFile, readdir } from "node:fs/promises";
import { existsSync, readdirSync } from "node:fs";
import { extname, join, relative } from "node:path";
import { homedir } from "node:os";
import { chromium } from "playwright-core";

const [site, widthArg, heightArg, reportPath] = process.argv.slice(2);
const [range, step = "1"] = widthArg.split(":");
const [min, max] = range.split("..").map(Number);
const widths = [];
for (let w = min; w <= max; w += Number(step)) widths.push(w);
const height = Number(heightArg);
const report = JSON.parse(await readFile(reportPath, "utf8"));
const TOLERANCE = 2;

async function htmlFiles(dir) {
  const out = [];
  for (const e of await readdir(dir, { withFileTypes: true })) {
    const p = join(dir, e.name);
    if (e.isDirectory()) out.push(...(await htmlFiles(p)));
    else if ([".html", ".htm"].includes(extname(p))) out.push(relative(site, p));
  }
  return out.sort();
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

const types = {
  ".css": "text/css",
  ".html": "text/html; charset=utf-8",
  ".woff2": "font/woff2",
  ".otf": "font/otf",
  ".ttf": "font/ttf",
};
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
  args: ["--hide-scrollbars", `--font-render-hinting=${process.env.HINTING ?? "none"}`],
});
const tab = await browser.newPage();

function measure() {
  const key = (el) => {
    const parts = [];
    for (let e = el; e && e.nodeType === 1; e = e.parentElement) {
      let i = 1;
      for (let s = e.previousElementSibling; s; s = s.previousElementSibling) if (s.localName === e.localName) i++;
      parts.unshift(`${e.localName}[${i}]`);
    }
    return "/" + parts.join("/");
  };
  const blockOf = (node) => {
    let e = node.parentElement;
    while (e && getComputedStyle(e).display === "inline") e = e.parentElement;
    return e;
  };
  const letter = /\p{L}/u;
  const alnum = /[\p{L}\p{N}]/u;
  const digit = /\p{N}/u;
  const blocks = new Map();
  const walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
  for (let t; (t = walker.nextNode()); ) {
    if (!t.data.trim()) continue;
    const b = blockOf(t);
    if (!blocks.has(b)) blocks.set(b, []);
    blocks.get(b).push(t);
  }
  const out = {};
  const range = document.createRange();
  for (const [block, texts] of blocks) {
    const style = getComputedStyle(block);
    const box = block.getBoundingClientRect();
    const right = box.right - parseFloat(style.borderRightWidth) - parseFloat(style.paddingRight);
    let overflow = 0;
    let top = null;
    let previous = "";
    const split = [];
    const all = texts.map((t) => t.data).join("");
    const hasDigit = (at) => {
      let [a, b] = [at, at];
      while (a > 0 && alnum.test(all[a - 1])) a--;
      while (b < all.length && alnum.test(all[b])) b++;
      return digit.test(all.slice(a, b));
    };
    let offset = 0;
    for (const t of texts) {
      const wbr = t.previousSibling?.nodeName === "WBR";
      for (let i = 0; i < t.data.length; i++) {
        range.setStart(t, i);
        range.setEnd(t, i + 1);
        const rect = range.getClientRects()[0];
        const c = t.data[i];
        if (rect && rect.width > 0) {
          if (
            top !== null &&
            rect.top > top + 4 &&
            letter.test(previous) &&
            letter.test(c) &&
            !(i === 0 && wbr) &&
            !hasDigit(offset + i)
          )
            split.push(i);
          top = rect.top;
          if (c.trim()) overflow = Math.max(overflow, rect.right - right);
        }
        previous = c;
      }
      offset += t.data.length;
    }
    out[key(block)] = { wrap: style.textWrapStyle || "auto", overflow, split: split.length > 0 };
  }
  return out;
}

const ours = {};
for (const page of report.pages) {
  for (const f of page.findings) {
    if (!["overflow", "mid-word"].includes(f.rule) || f.subject === "past the viewport's right edge") continue;
    for (const [a, b] of f.widths) {
      for (let w = a; w <= b; w++) {
        const k = `${page.page}|${w}|${f.path}|${f.rule}`;
        ours[k] = f.severity === "uncertain" ? "uncertain" : "found";
      }
    }
  }
}

const table = {};
const misses = [];
for (const file of await htmlFiles(site)) {
  await tab.setViewportSize({ width: widths[0], height });
  await tab.goto(`${origin}/${file}`, { waitUntil: "load" });
  await tab.evaluate(() => document.fonts.ready);
  for (const width of widths) {
    await tab.setViewportSize({ width, height });
    const blocks = await tab.evaluate(measure);
    for (const [path, b] of Object.entries(blocks)) {
      for (const [rule, chrome, near] of [
        ["overflow", b.overflow > 0.5, Math.abs(b.overflow) < TOLERANCE && b.overflow > -TOLERANCE],
        ["mid-word", b.split, false],
      ]) {
        const mine = ours[`${file}|${width}|${path}|${rule}`];
        if (near || mine === "uncertain") continue;
        const row = (table[`${b.wrap} ${rule}`] ??= { "both found": 0, "both clean": 0, "cssdiff only": 0, "Chrome only": 0 });
        const found = mine === "found";
        const cell = chrome && found ? "both found" : !chrome && !found ? "both clean" : found ? "cssdiff only" : "Chrome only";
        row[cell]++;
        if (cell === "cssdiff only" || cell === "Chrome only") misses.push(`${cell}: ${file} ${width}px ${path} ${rule} (${b.wrap})`);
      }
    }
  }
}
await browser.close();
server.close();

console.log("| Wrap, rule | Both found | Both clean | cssdiff only | Chrome only |");
console.log("|---|---|---|---|---|");
for (const [k, r] of Object.entries(table).sort()) {
  console.log(`| ${k} | ${r["both found"]} | ${r["both clean"]} | ${r["cssdiff only"]} | ${r["Chrome only"]} |`);
}
for (const m of misses) console.log(m);
