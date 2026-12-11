// Dump Chrome's getBoundingClientRect() for every element of every page at
// every width, keyed by cssdiff's structural path:
// {page: {width: {path: [x, y, width, height]}}}.
//
// usage: node chrome-boxes.mjs <site-dir> <base> <min..max:step> <height> <out.json>
import { createServer } from "node:http";
import { readFile, readdir, writeFile } from "node:fs/promises";
import { existsSync, readdirSync } from "node:fs";
import { extname, join, relative } from "node:path";
import { homedir } from "node:os";
import { chromium } from "playwright-core";

const [site, base, widthArg, heightArg, out] = process.argv.slice(2);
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
  ".svg": "image/svg+xml",
};
const server = createServer(async (req, res) => {
  let path = decodeURIComponent(new URL(req.url, "http://x").pathname);
  if (base && path.startsWith(base + "/")) path = path.slice(base.length);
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
const context = await browser.newContext({ javaScriptEnabled: false });
const tab = await context.newPage();

function dumpBoxes() {
  const out = {};
  const round = (v) => Math.round(v * 100) / 100;
  const walk = (parent, key) => {
    const seen = {};
    for (const el of parent.children) {
      const tag = el.localName;
      seen[tag] = (seen[tag] ?? 0) + 1;
      const k = `${key}/${tag}[${seen[tag]}]`;
      const r = el.getBoundingClientRect();
      out[k] = [round(r.x), round(r.y), round(r.width), round(r.height)];
      walk(el, k);
    }
  };
  walk(document, "");
  return out;
}

const result = {};
for (const file of await htmlFiles(site)) {
  await tab.setViewportSize({ width: widths[0], height });
  await tab.goto(`${origin}${base}/${file}`, { waitUntil: "load" });
  await tab.evaluate(() => document.fonts.ready);
  const byWidth = {};
  for (const width of widths) {
    await tab.setViewportSize({ width, height });
    byWidth[width] = await tab.evaluate(dumpBoxes);
  }
  result[file] = byWidth;
}

await browser.close();
server.close();
await writeFile(out, JSON.stringify(result));
