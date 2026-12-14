// Every visible text element's contrast with Chrome's own background colours
// (DevTools' `CSS.getBackgroundColors`), per theme, keyed by cssdiff's
// structural path: {theme: {page: {path: [ratio, needed, kind]}}}. `kind`:
// `flat` (one colour), `range` (gradient stops), `none` (Chrome cannot tell,
// e.g. overlapping content; each element is scrolled into view first),
// `image` or `opacity` (in the ancestor chain,
// which the API ignores). `ratio` is the lowest over the colours, or null.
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

function candidates() {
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
  const out = [];
  for (const [el, path] of paths) {
    const hasText = [...el.childNodes].some((n) => n.nodeType === 3 && n.textContent.trim());
    if (!hasText || !el.checkVisibility({ opacityProperty: true, visibilityProperty: true })) continue;
    const r = el.getBoundingClientRect();
    if (r.width <= 1 || r.height <= 1 || r.right <= 0 || r.bottom <= 0) continue;
    if (el.closest("[disabled], [aria-disabled=true]")?.matches("button, input, select, textarea, fieldset, optgroup, option, [aria-disabled=true]")) continue;
    if (el.closest("svg, script, style, title, head")) continue;
    const chain = [];
    for (let a = el; a; a = a.parentElement) chain.push(getComputedStyle(a));
    if (chain.some((s) => (["absolute", "fixed"].includes(s.position) && s.clip.startsWith("rect(")) || s.clipPath !== "none")) continue;
    const kind = chain.some((s) => s.backgroundImage !== "none")
      ? "image"
      : chain.some((s) => Number(s.opacity) < 1)
        ? "opacity"
        : null;
    // Chrome gives up on an element when a child with its own background
    // overlaps its text, so each text node is measured in its own wrapper,
    // then, with the wrappers gone, the element itself.
    for (const n of [...el.childNodes]) {
      if (n.nodeType !== 3 || !n.textContent.trim()) continue;
      const wrap = document.createElement("cssdiff-t");
      wrap.setAttribute("data-contrast-index", String(out.length));
      n.replaceWith(wrap);
      wrap.append(n);
    }
    el.setAttribute("data-contrast-self", String(out.length));
    out.push([path, getComputedStyle(el).color, kind]);
  }
  return out;
}

function ratios(items) {
  const canvas = document.createElement("canvas").getContext("2d", { willReadFrequently: true });
  const rgba = (css) => {
    canvas.clearRect(0, 0, 1, 1);
    canvas.fillStyle = "rgba(0,0,0,0)";
    canvas.fillStyle = css;
    canvas.fillRect(0, 0, 1, 1);
    const [r, g, b, a] = canvas.getImageData(0, 0, 1, 1).data;
    return a === 0 ? [0, 0, 0, 0] : [r / 255, g / 255, b / 255, a / 255];
  };
  const lum = ([r, g, b]) => {
    const l = (c) => (c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4);
    return 0.2126 * l(r) + 0.7152 * l(g) + 0.0722 * l(b);
  };
  return items.map(([text, colors]) => {
    const fg = rgba(text);
    let worst = null;
    for (const c of colors) {
      const bg = rgba(c);
      const over = fg.slice(0, 3).map((v, i) => v * fg[3] + bg[i] * (1 - fg[3]));
      const [l1, l2] = [lum(over), lum(bg)];
      const ratio = (Math.max(l1, l2) + 0.05) / (Math.min(l1, l2) + 0.05);
      worst = worst === null ? ratio : Math.min(worst, ratio);
    }
    return worst === null ? null : Math.round(worst * 100) / 100;
  });
}

const result = {};
for (const theme of themes) {
  const context = await browser.newContext({
    javaScriptEnabled: false,
    viewport: { width, height },
    colorScheme: theme === "dark" ? "dark" : "light",
  });
  const tab = await context.newPage();
  const cdp = await context.newCDPSession(tab);
  await cdp.send("DOM.enable");
  await cdp.send("CSS.enable");
  const byPage = {};
  for (const file of await htmlFiles(site)) {
    await tab.goto(`${origin}${base}/${file}`, { waitUntil: "load" });
    await tab.evaluate(() => document.fonts.ready);
    if (theme.includes(":")) {
      const [attr, value] = theme.split(":")[1].split("=");
      await tab.evaluate(([a, v]) => {
        // A theme switched after load would be read mid-transition.
        const still = document.createElement("style");
        still.textContent = "*, ::before, ::after { transition: none !important; animation: none !important }";
        document.head.append(still);
        const root = document.documentElement;
        root.setAttribute(a, a === "class" ? `${root.className} ${v}`.trim() : v);
      }, [attr, value]);
    }
    const items = await tab.evaluate(candidates);
    const { root } = await cdp.send("DOM.getDocument", { depth: 0 });
    const { nodeIds } = await cdp.send("DOM.querySelectorAll", { nodeId: root.nodeId, selector: "[data-contrast-index]" });
    const found = items.map(() => []);
    for (const nodeId of nodeIds) {
      const { attributes } = await cdp.send("DOM.getAttributes", { nodeId });
      const index = Number(attributes[attributes.indexOf("data-contrast-index") + 1]);
      await cdp.send("DOM.scrollIntoViewIfNeeded", { nodeId }).catch(() => {});
      found[index].push(await cdp.send("CSS.getBackgroundColors", { nodeId }));
    }
    await tab.evaluate(() => document.querySelectorAll("cssdiff-t").forEach((w) => w.replaceWith(...w.childNodes)));
    const whole = await cdp.send("DOM.querySelectorAll", { nodeId: root.nodeId, selector: "[data-contrast-self]" });
    for (const nodeId of whole.nodeIds) {
      const { attributes } = await cdp.send("DOM.getAttributes", { nodeId });
      const index = Number(attributes[attributes.indexOf("data-contrast-self") + 1]);
      if (found[index].some((r) => r.backgroundColors?.length)) continue;
      await cdp.send("DOM.scrollIntoViewIfNeeded", { nodeId }).catch(() => {});
      found[index].push(await cdp.send("CSS.getBackgroundColors", { nodeId }));
    }
    const measured = found.map((runs) => runs.find((r) => r.backgroundColors?.length) ?? runs[0] ?? {});
    const computed = await tab.evaluate(ratios, items.map(([, color], i) => [color, measured[i].backgroundColors ?? []]));
    const out = {};
    items.forEach(([path, , chainKind], i) => {
      const bg = measured[i];
      const colors = bg.backgroundColors ?? [];
      const size = parseFloat(bg.computedFontSize);
      const weight = Number(bg.computedFontWeight);
      const needed = size >= 24 || (weight >= 700 && size >= 18.66) ? 3 : 4.5;
      const kind = chainKind ?? (colors.length === 0 ? "none" : colors.length > 1 ? "range" : "flat");
      out[path] = [computed[i], needed, kind];
    });
    byPage[file] = out;
  }
  result[theme.split(":")[0]] = byPage;
  await context.close();
}

await browser.close();
server.close();
await writeFile(out, JSON.stringify(result));
