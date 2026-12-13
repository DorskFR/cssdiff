// Elements whose role needs a name and that Chrome's accessibility tree names
// with nothing, keyed by cssdiff's structural path: {page: {path: role}}.
//
// With `all`, every node Chrome exposes instead: {page: {path: [role, name]}}.
//
// usage: node chrome-names.mjs <site-dir> <base> <width>x<height> <out.json> [all]
import { createServer } from "node:http";
import { readFile, readdir, writeFile } from "node:fs/promises";
import { existsSync, readdirSync } from "node:fs";
import { extname, join, relative } from "node:path";
import { homedir } from "node:os";
import { chromium } from "playwright-core";

const [site, base, sizeArg, out, mode] = process.argv.slice(2);
const all = mode === "all";
const [width, height] = sizeArg.split("x").map(Number);
const NAMED = new Set([
  "button", "checkbox", "combobox", "link", "listbox", "menuitem", "menuitemcheckbox",
  "menuitemradio", "option", "radio", "searchbox", "slider", "spinbutton", "switch", "tab",
  "textbox", "treeitem", "img", "image", "meter", "progressbar", "dialog", "alertdialog", "Iframe", "DisclosureTriangle",
]);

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

const types = { ".css": "text/css", ".html": "text/html; charset=utf-8", ".ttf": "font/ttf", ".woff2": "font/woff2", ".svg": "image/svg+xml" };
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
const browser = await chromium.launch({ executablePath: chromePath() });
const context = await browser.newContext({ javaScriptEnabled: false, viewport: { width, height } });
const tab = await context.newPage();
const cdp = await context.newCDPSession(tab);
await cdp.send("Accessibility.enable");

function pathOf() {
  if (this.getRootNode() !== document) return null;
  const steps = [];
  for (let el = this; el && el.parentElement !== null; el = el.parentElement) {
    let i = 1;
    for (let s = el.previousElementSibling; s; s = s.previousElementSibling) if (s.localName === el.localName) i++;
    steps.unshift(`${el.localName}[${i}]`);
  }
  return `/html[1]/${steps.join("/")}`;
}

const result = {};
for (const file of await htmlFiles(site)) {
  await tab.goto(`${origin}${base}/${file}`, { waitUntil: "load" });
  const { nodes } = await cdp.send("Accessibility.getFullAXTree");
  const unnamed = {};
  for (const n of nodes) {
    const role = n.role?.value;
    const name = (n.name?.value ?? "").trim();
    if (n.ignored || !n.backendDOMNodeId) continue;
    if (!all && (!NAMED.has(role) || name)) continue;
    const { object } = await cdp.send("DOM.resolveNode", { backendNodeId: n.backendDOMNodeId });
    const { result: r } = await cdp.send("Runtime.callFunctionOn", {
      objectId: object.objectId,
      functionDeclaration: pathOf.toString(),
      returnByValue: true,
    });
    if (r.value) unnamed[r.value] = all ? [role, name] : role;
  }
  result[file] = unnamed;
}
await browser.close();
server.close();
await writeFile(out, JSON.stringify(result));
