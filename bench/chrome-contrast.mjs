// WCAG 1.4.3 contrast failures as Chrome computes the colours, per theme,
// keyed by cssdiff's structural path: {theme: {page: {path: [ratio, needed, unknown]}}}.
// Themes: `light`, `dark` (prefers-color-scheme) or NAME:ATTRIBUTE=VALUE on <html>.
//
// usage: node chrome-contrast.mjs <site-dir> <base> <width>x<height> <themes> <out.json>
import { createServer } from "node:http";
import { readFile, readdir, writeFile } from "node:fs/promises";
import { existsSync, readdirSync } from "node:fs";
import { extname, join, relative } from "node:path";
import { homedir } from "node:os";
import { chromium } from "playwright-core";

const [site, base, sizeArg, themesArg, out] = process.argv.slice(2);
const [width, height] = sizeArg.split("x").map(Number);
const themes = themesArg.split(",");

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

const browser = await chromium.launch({ executablePath: chromePath(), args: ["--hide-scrollbars"] });

function failures() {
  const canvas = document.createElement("canvas").getContext("2d", { willReadFrequently: true });
  const rgba = (css) => {
    canvas.clearRect(0, 0, 1, 1);
    canvas.fillStyle = "rgba(0,0,0,0)";
    canvas.fillStyle = css;
    canvas.fillRect(0, 0, 1, 1);
    const [r, g, b, a] = canvas.getImageData(0, 0, 1, 1).data;
    return a === 0 ? [0, 0, 0, 0] : [r / a, g / a, b / a, a / 255];
  };
  const lum = ([r, g, b]) => {
    const l = (c) => (c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4);
    return 0.2126 * l(r) + 0.7152 * l(g) + 0.0722 * l(b);
  };
  const over = (p, [r, g, b, a]) => ({
    rgb: [r * a + p.rgb[0] * (1 - a), g * a + p.rgb[1] * (1 - a), b * a + p.rgb[2] * (1 - a)],
    unknown: p.unknown * (1 - a),
  });
  const mix = (p, q, t) => ({
    rgb: p.rgb.map((c, i) => c * (1 - t) + q.rgb[i] * t),
    unknown: p.unknown * (1 - t) + q.unknown * t,
  });
  const UNKNOWN = { rgb: [0, 0, 0], unknown: 1 };
  const known = (p) => (p.unknown >= 1 ? [0, 0, 0] : p.rgb.map((c) => Math.min(1, Math.max(0, c / (1 - p.unknown)))));
  const dark = getComputedStyle(document.documentElement).colorScheme.includes("dark") && matchMedia("(prefers-color-scheme: dark)").matches;
  const canvasColor = { rgb: dark ? [18 / 255, 18 / 255, 18 / 255] : [1, 1, 1], unknown: 0 };

  const paths = new Map();
  const walk = (parent, key) => {
    const seen = {};
    for (const el of parent.children) {
      const tag = el.localName;
      seen[tag] = (seen[tag] ?? 0) + 1;
      const k = `${key}/${tag}[${seen[tag]}]`;
      paths.set(el, k);
      walk(el, k);
    }
  };
  walk(document, "");

  const out = {};
  for (const [el, path] of paths) {
    const hasText = [...el.childNodes].some((n) => n.nodeType === 3 && n.textContent.trim());
    if (!hasText || !el.checkVisibility({ opacityProperty: true, visibilityProperty: true })) continue;
    const r = el.getBoundingClientRect();
    if (r.width <= 1 || r.height <= 1 || r.right <= 0 || r.bottom <= 0) continue;
    if (el.closest("[disabled], [aria-disabled=true]")?.matches("button, input, select, textarea, fieldset, optgroup, option, [aria-disabled=true]")) continue;
    if (el.closest("svg, script, style, title, head")) continue;
    const style = getComputedStyle(el);
    const text = rgba(style.color);
    if (text[3] === 0) continue;
    const chain = [];
    for (let a = el; a; a = a.parentElement) chain.unshift(a);
    const clipped = chain.some((a) => {
      const s = getComputedStyle(a);
      return (["absolute", "fixed"].includes(s.position) && s.clip.startsWith("rect(")) || s.clipPath !== "none";
    });
    if (clipped) continue;
    const paint = (i, under, withText) => {
      if (i === chain.length) return withText ? over(under, text) : under;
      const s = getComputedStyle(chain[i]);
      const layered = ["absolute", "fixed"].includes(s.position) && !["html", "body"].includes(chain[i].localName);
      const base = layered ? UNKNOWN : under;
      const own = s.backgroundImage !== "none" ? UNKNOWN : over(base, rgba(s.backgroundColor));
      return mix(under, paint(i + 1, own, withText), Number(s.opacity));
    };
    const bg = paint(0, canvasColor, false);
    const fg = paint(0, canvasColor, true);
    const [l1, l2] = [lum(known(fg)), lum(known(bg))];
    const ratio = (Math.max(l1, l2) + 0.05) / (Math.min(l1, l2) + 0.05);
    const size = parseFloat(style.fontSize);
    const large = size >= 24 || (Number(style.fontWeight) >= 700 && size >= 18.66);
    const needed = large ? 3 : 4.5;
    const unknown = Math.max(bg.unknown, fg.unknown) > 0.01;
    if (ratio + 0.005 < needed || unknown) out[path] = [Math.round(ratio * 100) / 100, needed, unknown];
  }
  return out;
}

const result = {};
for (const theme of themes) {
  const context = await browser.newContext({
    javaScriptEnabled: false,
    viewport: { width, height },
    colorScheme: theme === "dark" ? "dark" : "light",
  });
  const tab = await context.newPage();
  const byPage = {};
  for (const file of await htmlFiles(site)) {
    await tab.goto(`${origin}${base}/${file}`, { waitUntil: "load" });
    await tab.evaluate(() => document.fonts.ready);
    if (theme.includes(":")) {
      const [attr, value] = theme.split(":")[1].split("=");
      await tab.evaluate(([a, v]) => {
        const root = document.documentElement;
        root.setAttribute(a, a === "class" ? `${root.className} ${v}`.trim() : v);
      }, [attr, value]);
    }
    byPage[file] = await tab.evaluate(failures);
  }
  result[theme.split(":")[0]] = byPage;
  await context.close();
}

await browser.close();
server.close();
await writeFile(out, JSON.stringify(result));
