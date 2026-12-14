// Where Chrome's pointer lands on every target, and how many visual rows of text
// a selector's elements hold: {page: {media, hits: {path: [x, y, w, h]},
// rows: {path: n}}}. A target's hit area is the box of the 1px samples whose
// `elementFromPoint` is the target or inside it, every other target taking no
// pointer events (pseudo-elements included), so overlapping areas are whole.
// Rows: the text's client rects, one row per run of rects whose vertical
// centres lie within half the shorter rect. `mobile`: a touch phone
// (`pointer: coarse`, `hover: none`).
//
// usage: node chrome-targets.mjs <site-dir> <width>x<height> <row-selector> <out.json> [mobile]
import { createServer } from "node:http";
import { readFile, readdir, writeFile } from "node:fs/promises";
import { existsSync, readdirSync } from "node:fs";
import { extname, join, relative } from "node:path";
import { homedir } from "node:os";
import { chromium } from "playwright-core";

const [site, sizeArg, rowSelector, out, device] = process.argv.slice(2);
const [width, height] = sizeArg.split("x").map(Number);
const mobile = device === "mobile";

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
  args: ["--hide-scrollbars", "--font-render-hinting=none"],
});
const context = await browser.newContext({ viewport: { width, height }, hasTouch: mobile, isMobile: mobile });
const tab = await context.newPage();
const result = {};

function probe(rowSelector) {
  const key = (el) => {
    const parts = [];
    for (let e = el; e && e.nodeType === 1; e = e.parentElement) {
      let i = 1;
      for (let s = e.previousElementSibling; s; s = s.previousElementSibling) if (s.localName === e.localName) i++;
      parts.unshift(`${e.localName}[${i}]`);
    }
    return "/" + parts.join("/");
  };
  const roles = ["button", "link", "tab", "checkbox", "radio", "switch", "menuitem", "option", "slider"];
  const targets = [...document.querySelectorAll("a[href], button, select, textarea, summary, input, [role]")].filter(
    (e) =>
      (e.localName !== "input" || e.type !== "hidden") &&
      (!e.hasAttribute("role") || e.matches("a[href], button, select, textarea, summary, input") || roles.includes(e.getAttribute("role"))) &&
      e.getBoundingClientRect().width > 0,
  );
  const style = document.createElement("style");
  style.textContent = "[data-probe-off], [data-probe-off]::before, [data-probe-off]::after { pointer-events: none !important; }";
  document.head.append(style);
  const hits = {};
  for (const t of targets) {
    for (const u of targets) if (u !== t) u.setAttribute("data-probe-off", "");
    const r = t.getBoundingClientRect();
    const pad = 60;
    let [x0, y0, x1, y1] = [Infinity, Infinity, -Infinity, -Infinity];
    for (let y = Math.floor(r.top - pad); y <= r.bottom + pad; y++) {
      for (let x = Math.floor(r.left - pad); x <= r.right + pad; x++) {
        const e = document.elementFromPoint(x + 0.5, y + 0.5);
        if (e && t.contains(e)) {
          x0 = Math.min(x0, x);
          y0 = Math.min(y0, y);
          x1 = Math.max(x1, x + 1);
          y1 = Math.max(y1, y + 1);
        }
      }
    }
    for (const u of targets) u.removeAttribute("data-probe-off");
    if (x1 > x0) hits[key(t)] = [x0, y0, x1 - x0, y1 - y0];
  }
  style.remove();
  const rows = {};
  const range = document.createRange();
  for (const el of document.querySelectorAll(rowSelector)) {
    const rects = [];
    const walker = document.createTreeWalker(el, NodeFilter.SHOW_TEXT);
    for (let t; (t = walker.nextNode()); ) {
      if (!t.data.trim()) continue;
      range.selectNodeContents(t);
      for (const r of range.getClientRects()) if (r.width > 0.5) rects.push(r);
    }
    rects.sort((a, b) => a.top + a.height / 2 - (b.top + b.height / 2));
    let n = 0;
    let last = null;
    for (const r of rects) {
      const mid = r.top + r.height / 2;
      if (!last || Math.abs(mid - (last.top + last.height / 2)) > Math.min(r.height, last.height) / 2) n++;
      last = r;
    }
    rows[key(el)] = n;
  }
  const media = Object.fromEntries(
    ["(pointer: coarse)", "(any-pointer: coarse)", "(hover: none)"].map((q) => [q, matchMedia(q).matches]),
  );
  return { media, hits, rows };
}

for (const file of await htmlFiles(site)) {
  await tab.goto(`${origin}/${file}`, { waitUntil: "load" });
  await tab.evaluate(() => document.fonts.ready);
  result[file] = await tab.evaluate(probe, rowSelector);
}

await browser.close();
server.close();
await writeFile(out, JSON.stringify(result));
