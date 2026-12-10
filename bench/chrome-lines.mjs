// Dump where Chrome breaks every text block of a site at every width, keyed by
// the structural path cssdiff uses: {page: {width: {path: {lines: [...]}}}}.
//
// usage: node chrome-lines.mjs <site-dir> <min..max:step> <height> <out.json>
import { createServer } from "node:http";
import { readFile, readdir, writeFile } from "node:fs/promises";
import { existsSync, readdirSync } from "node:fs";
import { extname, join, relative } from "node:path";
import { homedir } from "node:os";
import { chromium } from "playwright-core";

const [site, widthArg, heightArg, out] = process.argv.slice(2);
const [range, step = "1"] = widthArg.split(":");
const [min, max] = range.split("..").map(Number);
const widths = [];
for (let w = min; w <= max; w += Number(step)) widths.push(w);
const height = Number(heightArg);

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

// Linux Chrome hints fonts by default and rounds every glyph advance to a whole
// pixel; with hinting off it positions glyphs fractionally, as cssdiff does.
const hinting = process.env.HINTING ?? "none";
const browser = await chromium.launch({
  executablePath: chromePath(),
  args: ["--hide-scrollbars", `--font-render-hinting=${hinting}`],
});
const tab = await browser.newPage();
const result = {};

function dumpLines() {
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
    const lines = [];
    let top = null;
    let current = "";
    for (const t of texts) {
      for (let i = 0; i < t.data.length; i++) {
        range.setStart(t, i);
        range.setEnd(t, i + 1);
        const rect = range.getClientRects()[0];
        if (rect && rect.width > 0) {
          if (top !== null && rect.top > top + 4) {
            lines.push(current);
            current = "";
          }
          top = rect.top;
        }
        current += t.data[i];
      }
    }
    lines.push(current);
    out[key(block)] = { lines: lines.map((l) => l.replace(/\s+/g, " ").trim()).filter(Boolean) };
  }
  return out;
}

for (const file of await htmlFiles(site)) {
  await tab.setViewportSize({ width: widths[0], height });
  await tab.goto(`${origin}/${file}`, { waitUntil: "load" });
  await tab.evaluate(() => document.fonts.ready);
  const byWidth = {};
  for (const width of widths) {
    await tab.setViewportSize({ width, height });
    byWidth[width] = await tab.evaluate(dumpLines);
  }
  result[file] = byWidth;
}

await browser.close();
server.close();
await writeFile(out, JSON.stringify(result));
