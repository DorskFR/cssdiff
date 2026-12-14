// Every visible text element's contrast with Chrome's own background colours
// (DevTools' `CSS.getBackgroundColors`), per theme, keyed by cssdiff's
// structural path: {theme: {page: {path: [ratio, needed, kind, color,
// backgrounds, leaf, control]}}}. `leaf`: no child elements; `control`: the
// element is focusable. `kind`:
// `flat` (one colour), `range` (gradient stops), `none` (Chrome cannot tell,
// e.g. overlapping content; each element is scrolled into view first),
// `image` or `opacity` (in the ancestor chain,
// which the API ignores). `ratio` is the lowest over the colours, or null.
// Themes: `light`, `dark` (prefers-color-scheme) or NAME:ATTRIBUTE=VALUE on <html>.
// State, as cssdiff forces it: `hover` on every element at once, or `focus` on
// each focusable control alone (`:focus-within` on its ancestors), which then
// lists only the text inside a control.
//
// usage: node chrome-contrast.mjs <site-dir> <base> <width>x<height> <themes> <out.json> [hover|focus]
import { createServer } from "node:http";
import { readFile, readdir, writeFile } from "node:fs/promises";
import { existsSync, readdirSync } from "node:fs";
import { extname, join, relative } from "node:path";
import { homedir } from "node:os";
import { chromium } from "playwright-core";

const [site, base, sizeArg, themesArg, out, state] = process.argv.slice(2);
if (state && !["hover", "focus"].includes(state)) throw new Error(`unknown state ${state}`);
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
  const focusable = (el) => {
    if (el.matches("button, input, select, textarea") && el.hasAttribute("disabled")) return false;
    if (el.hasAttribute("tabindex")) return Number.parseInt(el.getAttribute("tabindex"), 10) >= 0;
    if (el.matches("a[href], area[href], button, select, textarea, iframe, summary")) return true;
    if (el.localName === "input") return el.getAttribute("type")?.toLowerCase() !== "hidden";
    return el.hasAttribute("contenteditable") && el.getAttribute("contenteditable") !== "false";
  };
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
  let controls = 0;
  for (const [el, path] of paths) {
    const hasText = [...el.childNodes].some((n) => n.nodeType === 3 && n.textContent.trim());
    // A display: contents element has no box: its text is where its contents are.
    const boxless = getComputedStyle(el).display === "contents";
    const shown = (e) => e.checkVisibility({ opacityProperty: true, visibilityProperty: true });
    if (!hasText || !(boxless ? getComputedStyle(el).visibility === "visible" && shown(el.parentElement) : shown(el))) continue;
    const span = document.createRange();
    span.selectNodeContents(el);
    const r = boxless ? span.getBoundingClientRect() : el.getBoundingClientRect();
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
    const leaf = el.children.length === 0;
    let control = el;
    while (control && (control === document.body || !focusable(control))) control = control.parentElement;
    if (control && !control.hasAttribute("data-contrast-control")) {
      control.setAttribute("data-contrast-control", String(controls++));
    }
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
    const ctl = control ? Number(control.getAttribute("data-contrast-control")) : -1;
    out.push([path, getComputedStyle(el).color, kind, leaf, control === el, ctl]);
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
    const [attr, value] = theme.includes(":") ? theme.split(":")[1].split("=") : [];
    await tab.evaluate(([a, v]) => {
      // Colours are read at the end of their transitions, which can still be
      // running at load (from the UA style) or start with a theme or state.
      const still = document.createElement("style");
      still.textContent = "*, ::before, ::after { transition: none !important; animation: none !important }";
      document.head.append(still);
      const root = document.documentElement;
      if (a) root.setAttribute(a, a === "class" ? `${root.className} ${v}`.trim() : v);
    }, [attr, value]);
    // A second DOM.getDocument would drop the forced pseudo-classes.
    let { root } = await cdp.send("DOM.getDocument", { depth: 0 });
    const force = (nodeId, forcedPseudoClasses) =>
      cdp.send("CSS.forcePseudoState", { nodeId, forcedPseudoClasses }).catch(() => {});
    if (state === "hover") {
      const all = await cdp.send("DOM.querySelectorAll", { nodeId: root.nodeId, selector: "*" });
      for (const nodeId of all.nodeIds) await force(nodeId, ["hover"]);
    }
    const items = await tab.evaluate(candidates);
    const found = items.map(() => []);
    const colors = items.map(([, color]) => color);
    const background = async (index, nodeId) => {
      await cdp.send("DOM.scrollIntoViewIfNeeded", { nodeId }).catch(() => {});
      found[index].push(await cdp.send("CSS.getBackgroundColors", { nodeId }));
    };
    let listed = items.map(() => true);
    if (state === "focus") {
      root = (await cdp.send("DOM.getDocument", { depth: -1 })).root;
      const parent = new Map();
      const runs = items.map(() => []);
      const self = [];
      const controls = [];
      const index = (node, name) => {
        const at = node.attributes?.indexOf(name) ?? -1;
        return at < 0 ? null : Number(node.attributes[at + 1]);
      };
      const visit = (node) => {
        if (node.nodeType === 1) {
          const run = index(node, "data-contrast-index");
          if (run !== null) runs[run].push(node.nodeId);
          const own = index(node, "data-contrast-self");
          if (own !== null) self[own] = node.nodeId;
          const control = index(node, "data-contrast-control");
          if (control !== null) controls[control] = node.nodeId;
        }
        for (const child of node.children ?? []) {
          if (child.nodeType === 1) parent.set(child.nodeId, node.nodeType === 1 ? node.nodeId : null);
          visit(child);
        }
      };
      visit(root);
      listed = items.map((item) => item[5] >= 0);
      for (const [control, nodeId] of controls.entries()) {
        const inside = items.flatMap((item, i) => (item[5] === control ? [i] : []));
        const ancestors = [];
        for (let a = parent.get(nodeId); a; a = parent.get(a)) ancestors.push(a);
        await force(nodeId, ["focus", "focus-visible"]);
        for (const a of ancestors) await force(a, ["focus-within"]);
        for (const i of inside) {
          for (const run of runs[i]) await background(i, run);
          if (!found[i].some((r) => r.backgroundColors?.length)) await background(i, self[i]);
          const { computedStyle } = await cdp.send("CSS.getComputedStyleForNode", { nodeId: self[i] });
          colors[i] = computedStyle.find((p) => p.name === "color").value;
        }
        for (const a of [nodeId, ...ancestors]) await force(a, []);
      }
    } else {
      const { nodeIds } = await cdp.send("DOM.querySelectorAll", { nodeId: root.nodeId, selector: "[data-contrast-index]" });
      for (const nodeId of nodeIds) {
        const { attributes } = await cdp.send("DOM.getAttributes", { nodeId });
        await background(Number(attributes[attributes.indexOf("data-contrast-index") + 1]), nodeId);
      }
      await tab.evaluate(() => document.querySelectorAll("cssdiff-t").forEach((w) => w.replaceWith(...w.childNodes)));
      const whole = await cdp.send("DOM.querySelectorAll", { nodeId: root.nodeId, selector: "[data-contrast-self]" });
      for (const nodeId of whole.nodeIds) {
        const { attributes } = await cdp.send("DOM.getAttributes", { nodeId });
        const index = Number(attributes[attributes.indexOf("data-contrast-self") + 1]);
        if (!found[index].some((r) => r.backgroundColors?.length)) await background(index, nodeId);
      }
    }
    const measured = found.map((runs) => runs.find((r) => r.backgroundColors?.length) ?? runs[0] ?? {});
    const computed = await tab.evaluate(ratios, colors.map((color, i) => [color, measured[i].backgroundColors ?? []]));
    const out = {};
    items.forEach(([path, , chainKind, leaf, control], i) => {
      if (!listed[i]) return;
      const bg = measured[i];
      const backgrounds = bg.backgroundColors ?? [];
      const size = parseFloat(bg.computedFontSize);
      const weight = Number(bg.computedFontWeight);
      const needed = size >= 24 || (weight >= 700 && size >= 18.66) ? 3 : 4.5;
      const kind = chainKind ?? (backgrounds.length === 0 ? "none" : backgrounds.length > 1 ? "range" : "flat");
      out[path] = [computed[i], needed, kind, colors[i], backgrounds, leaf, control];
    });
    byPage[file] = out;
  }
  result[theme.split(":")[0]] = byPage;
  await context.close();
}

await browser.close();
server.close();
await writeFile(out, JSON.stringify(result));
