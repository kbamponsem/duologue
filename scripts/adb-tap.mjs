#!/usr/bin/env node
// Developer helper for the Android emulator: taps the first UI node whose
// visible text or content description matches the query.
//
//   node scripts/adb-tap.mjs "Models"
//   node scripts/adb-tap.mjs "Download" --contains
//
// Uses `adb exec-out uiautomator dump` (accessibility tree), so it works with
// both native Android views and Tauri's WebView (when the WebView exposes its
// accessibility nodes). Exits non-zero if nothing matches within the timeout.

import { execFileSync } from "node:child_process";

const ADB = process.env.ADB || "adb";
const [query, ...flags] = process.argv.slice(2);
const contains = flags.includes("--contains");
const timeoutMs = Number(process.env.TAP_TIMEOUT_MS || 20000);

if (!query) {
  console.error("usage: node scripts/adb-tap.mjs <text> [--contains]");
  process.exit(2);
}

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

function dumpUi() {
  try {
    const raw = execFileSync(ADB, ["exec-out", "uiautomator", "dump", "/dev/tty"], {
      encoding: "utf8",
      stdio: ["ignore", "pipe", "pipe"],
    });
    const start = raw.indexOf("<?xml");
    const end = raw.lastIndexOf("</hierarchy>");
    return start >= 0 && end > start ? raw.slice(start, end + "</hierarchy>".length) : "";
  } catch {
    return "";
  }
}

function decodeEntities(value) {
  return value
    .replace(/&amp;/g, "&")
    .replace(/&lt;/g, "<")
    .replace(/&gt;/g, ">")
    .replace(/&quot;/g, '"')
    .replace(/&#39;|&apos;/g, "'");
}

function findNode(xml) {
  let fallback = null;
  for (const match of xml.matchAll(/<node\b[^>]*>/g)) {
    const tag = match[0];
    const text = decodeEntities((tag.match(/\btext="([^"]*)"/) || [])[1] || "");
    const desc = decodeEntities((tag.match(/\bcontent-desc="([^"]*)"/) || [])[1] || "");
    const bounds = (tag.match(/\bbounds="\[(\d+),(\d+)\]\[(\d+),(\d+)\]"/) || []).slice(1).map(Number);
    if (bounds.length !== 4) continue;
    const candidates = [text, desc].filter(Boolean);
    for (const candidate of candidates) {
      if (candidate.trim() === query) return { label: candidate, bounds, exact: true };
      if (contains && candidate.includes(query) && !fallback) {
        fallback = { label: candidate, bounds, exact: false };
      }
    }
  }
  return fallback;
}

const deadline = Date.now() + timeoutMs;
while (Date.now() < deadline) {
  const xml = dumpUi();
  const found = xml ? findNode(xml) : null;
  if (found) {
    const [x1, y1, x2, y2] = found.bounds;
    const x = Math.round((x1 + x2) / 2);
    const y = Math.round((y1 + y2) / 2);
    execFileSync(ADB, ["shell", "input", "tap", String(x), String(y)]);
    console.log(`tapped "${found.label}" (${found.exact ? "exact" : "contains"}) at ${x},${y}`);
    process.exit(0);
  }
  await sleep(700);
}

console.error(`could not find a node matching "${query}" within ${timeoutMs} ms`);
process.exit(1);
