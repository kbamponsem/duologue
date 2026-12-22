#!/usr/bin/env node
// Enforces design.md (v2): design tokens for light + dark themes, reader-theme
// override allowance, the two-destination shell, banned legacy classes, raw
// hex colour hygiene and copy rules. Run with `pnpm check:design`.

import { readFileSync, readdirSync, statSync } from "node:fs";
import { dirname, extname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const failures = [];
const notes = [];

function read(relativePath) {
  return readFileSync(join(root, relativePath), "utf8");
}

function fail(message) {
  failures.push(message);
}

// ---------- 1. Token blocks vs style.css ----------

const design = read("design.md");
const css = read("src/style.css");

function jsonBlock(tag) {
  const match = design.match(new RegExp("```json " + tag + "\\n([\\s\\S]*?)```"));
  if (!match) {
    fail(`design.md is missing the \`\`\`json ${tag}\`\`\` block`);
    return null;
  }
  try {
    return JSON.parse(match[1]);
  } catch (error) {
    fail(`design.md ${tag} JSON is invalid: ${error.message}`);
    return null;
  }
}

function cssVarsFrom(blockStartPattern) {
  const match = css.match(blockStartPattern);
  if (!match) return null;
  const open = css.indexOf("{", match.index);
  const close = css.indexOf("}", open);
  const vars = new Map();
  for (const line of css.slice(open + 1, close).split("\n")) {
    const m = line.match(/^\s*--([a-z0-9-]+)\s*:\s*([^;]+);/i);
    if (m) vars.set(m[1], m[2].trim().toLowerCase());
  }
  return vars;
}

const lightTokens = jsonBlock("tokens");
const darkTokens = jsonBlock("tokens-dark");
const lightVars = cssVarsFrom(/:root\s*\{/m);
const darkVars = cssVarsFrom(/:root\[data-theme="dark"\]\s*\{/m);

if (!lightVars) fail("src/style.css is missing the light :root token block");
if (!darkVars) fail('src/style.css is missing the :root[data-theme="dark"] token block');

function compareTokens(label, tokens, vars) {
  if (!tokens || !vars) return;
  for (const [name, expected] of Object.entries(tokens)) {
    const actual = vars.get(name);
    if (actual === undefined) fail(`src/style.css ${label} is missing --${name} (expected ${expected})`);
    else if (actual !== String(expected).toLowerCase()) {
      fail(`${label} token --${name}: style.css has "${actual}", design.md says "${expected}"`);
    }
  }
  notes.push(`checked ${Object.keys(tokens).length} ${label} tokens`);
}

compareTokens("light", lightTokens, lightVars);
compareTokens("dark", darkTokens, darkVars);

if (lightTokens && darkTokens) {
  const lightKeys = Object.keys(lightTokens).sort().join(",");
  const darkKeys = Object.keys(darkTokens).sort().join(",");
  if (lightKeys !== darkKeys) fail("tokens and tokens-dark must declare exactly the same keys");
}

// ---------- helper: iterate CSS declaration blocks ----------

function eachCssBlock(text, callback) {
  const re = /\{([^{}]*)\}/g;
  let m;
  while ((m = re.exec(text))) {
    const selector = text.slice(text.lastIndexOf("}", m.index) + 1, m.index).trim();
    callback(selector, m[1], m.index);
  }
}

// ---------- 2. Raw hex colours outside the token / reader-theme blocks ----------

const DOCUMENTED_LITERALS = new Set(["#fff"]); // white text on the error toast fill
eachCssBlock(css.replace(/\/\*[\s\S]*?\*\//g, ""), (selector, body) => {
  if (selector.includes(":root") || selector.includes("data-reader-theme")) return;
  for (const match of body.matchAll(/#[0-9a-fA-F]{3,8}\b/g)) {
    const literal = match[0].toLowerCase();
    if (!DOCUMENTED_LITERALS.has(literal)) {
      fail(`src/style.css: literal colour ${match[0]} in "${selector}" is not a token`);
    }
  }
});

// Reader themes: every colour in the design.md table must be present as an
// override for paper, paper-text, translation-ink and rule.
const readerThemes = [
  ["paper", "#fcfbf7", "#23211d", "#7a5a2e"],
  ["linen", "#f4efe3", "#2b2722", "#6b4f22"],
  ["slate", "#222a27", "#d7dcd8", "#c9a36a"],
  ["ink", "#101512", "#c9cfcb", "#d0a26a"],
];
let readerThemeCount = 0;
eachCssBlock(css.replace(/\/\*[\s\S]*?\*\//g, ""), (selector, body) => {
  const theme = readerThemes.find(([name]) => selector === `[data-reader-theme="${name}"]`);
  if (!theme) return;
  readerThemeCount += 1;
  const [, paper, ink, translation] = theme;
  const lower = body.toLowerCase();
  if (!lower.includes(`--paper: ${paper}`)) fail(`reader theme "${theme[0]}": --paper should be ${paper}`);
  if (!lower.includes(`--paper-text: ${ink}`)) fail(`reader theme "${theme[0]}": --paper-text should be ${ink}`);
  if (!lower.includes(`--translation-ink: ${translation}`)) fail(`reader theme "${theme[0]}": --translation-ink should be ${translation}`);
  if (!lower.includes("--rule:")) fail(`reader theme "${theme[0]}": missing --rule override`);
});
if (readerThemeCount !== readerThemes.length) {
  fail(`style.css should define ${readerThemes.length} reader themes; found ${readerThemeCount}`);
} else {
  notes.push("checked 4 reader themes");
}

// ---------- 3. Application shell: two destinations + Setup button ----------

const app = read("src/App.vue");
if (!/class="[^"]*\btop-dests\b/.test(app)) fail("App.vue is missing the desktop destination links (.top-dests)");
if (!/class="[^"]*\bbottombar\b/.test(app)) fail("App.vue is missing the phone bottom bar (.bottombar)");
for (const label of ["Library", "Reading"]) {
  if (!new RegExp(`<button[^>]*class="dest"[^>]*>[\\s\\S]*?${label}`).test(app.replace(/\n/g, " "))) {
    fail(`App.vue is missing the "${label}" destination`);
  }
}
if (!/class="[^"]*\bsetup-btn\b/.test(app)) fail("App.vue is missing the Setup button (.setup-btn)");
if (!/<SetupSheet\b/.test(app)) fail("App.vue must host the Setup sheet");
for (const forbidden of ["Models", "Settings"]) {
  const destPattern = new RegExp(`class="dest"[^>]*>[\\s\\S]{0,200}?${forbidden}\\s*<`, "m");
  if (destPattern.test(app)) fail(`App.vue: "${forbidden}" must not be a top-level destination (it lives in Setup)`);
}
notes.push("two-destination shell with Setup sheet present");

// ---------- 4. Banned legacy classes ----------

const banned = [
  "card",
  "tab",
  "section-head",
  "lang-rail",
  "pair-badge",
  "para-pair",
  "chapter-select",
  "view-toggle",
  "floating-pill",
  "settings-card",
  "more-card",
  "card-title",
  "actions-bar",
  "book-header",
  "sidebar",
  "para-line",
];

function walk(dir, extensions, out = []) {
  for (const entry of readdirSync(dir)) {
    const full = join(dir, entry);
    if (statSync(full).isDirectory()) walk(full, extensions, out);
    else if (extensions.includes(extname(full))) out.push(full);
  }
  return out;
}

for (const file of walk(join(root, "src"), [".vue", ".ts", ".css"])) {
  const text = readFileSync(file, "utf8");
  const rel = file.slice(root.length + 1);
  for (const name of banned) {
    let hit = false;
    if (extname(file) === ".css") {
      hit = new RegExp(`\\.${name}(?![a-z0-9-])`).test(text);
    } else if (extname(file) === ".vue") {
      const template = text.slice(text.indexOf("<template>"));
      hit =
        new RegExp(`class="[^"]*(?<![a-z0-9-])${name}(?![a-z0-9-])[^"]*"`).test(template) ||
        new RegExp(`'${name}'|"${name}"`).test(template);
    } else {
      hit = new RegExp(`class="[^"]*(?<![a-z0-9-])${name}(?![a-z0-9-])[^"]*"`).test(text);
    }
    if (hit) fail(`${rel}: legacy class "${name}" is not allowed by design.md`);
  }
}

// ---------- 5. Copy rules in Vue templates ----------

const BANNED_GLYPHS = [
  ["→", "right arrow"],
  ["←", "left arrow"],
  ["·", "middle dot"],
  ["—", "em dash"],
];

function stripInterpolations(value) {
  return value.replace(/\{\{[\s\S]*?\}\}/g, " ");
}

function plainText(html) {
  return html
    .replace(/<[^>]+>/g, " ")
    .replace(/&[a-z]+;/gi, " ")
    .replace(/\s+/g, " ")
    .trim();
}

let copyChecked = 0;
for (const file of walk(join(root, "src"), [".vue"])) {
  const text = readFileSync(file, "utf8");
  const rel = file.slice(root.length + 1);
  const start = text.indexOf("<template>");
  const end = text.lastIndexOf("</template>");
  if (start < 0 || end < 0) continue;
  const template = text.slice(start + "<template>".length, end).replace(/<!--[\s\S]*?-->/g, "");
  copyChecked += 1;

  for (const [glyph, name] of BANNED_GLYPHS) {
    if (template.includes(glyph)) fail(`${rel}: ${name} ("${glyph}") is not allowed in the interface`);
  }

  const labelRe = /<(button|h1|h2|h3|h4|summary|label|option|dt)\b[^>]*>([\s\S]*?)<\/\1>/g;
  for (const match of template.matchAll(labelRe)) {
    const tag = match[1];
    const inner = plainText(stripInterpolations(match[2]));
    const caps = inner.match(/\b[A-Z]{4,}\b/g);
    if (caps) fail(`${rel}: <${tag}> label "${inner}" has an all-caps word (${caps.join(", ")}); use sentence case`);
  }

  for (const attr of template.matchAll(/\b(aria-label|title|placeholder)="([^"]+)"/g)) {
    if (attr[2].includes("{{")) continue;
    if (/→|←|·/.test(attr[2])) fail(`${rel}: ${attr[1]}="${attr[2]}" uses a banned glyph`);
    const caps = attr[2].match(/\b[A-Z]{4,}\b/g);
    if (caps) fail(`${rel}: ${attr[1]}="${attr[2]}" has an all-caps word (${caps.join(", ")})`);
  }
}
notes.push(`checked copy rules in ${copyChecked} Vue templates`);

// ---------- Report ----------

if (failures.length > 0) {
  console.error("design check failed:");
  for (const failure of failures) console.error("  ✗ " + failure);
  process.exit(1);
}
console.log("design check passed");
for (const note of notes) console.log("  ✓ " + note);
