#!/usr/bin/env node
// Developer helper: evaluate JavaScript in the first page of a Chrome /
// Android WebView DevTools endpoint.
//
//   adb forward tcp:9333 localabstract:webview_devtools_remote_<pid>
//   node scripts/cdp-eval.mjs 9333 "document.body.innerText"
//
// Optional third argument is a path to a JS file; it is evaluated as an
// async function body so it can use `await` (for example to click through UI).

import { readFileSync } from "node:fs";

const [port = "9333", expressionArg = "document.title", file] = process.argv.slice(2);
const expression = file ? `(async () => { ${readFileSync(file, "utf8")} })()` : expressionArg;

const targets = await (await fetch(`http://127.0.0.1:${port}/json`)).json();
const page = targets.find((t) => t.type === "page") ?? targets[0];
if (!page) {
  console.error("no page target found");
  process.exit(1);
}

const ws = new WebSocket(page.webSocketDebuggerUrl);
let id = 0;
const pending = new Map();

function send(method, params = {}) {
  return new Promise((resolve, reject) => {
    id += 1;
    pending.set(id, { resolve, reject });
    ws.send(JSON.stringify({ id, method, params }));
  });
}

ws.addEventListener("message", (event) => {
  const message = JSON.parse(event.data);
  if (message.id && pending.has(message.id)) {
    const { resolve, reject } = pending.get(message.id);
    pending.delete(message.id);
    if (message.error) reject(new Error(JSON.stringify(message.error)));
    else resolve(message.result);
  }
});

await new Promise((resolve, reject) => {
  ws.addEventListener("open", resolve, { once: true });
  ws.addEventListener("error", reject, { once: true });
});

try {
  const result = await send("Runtime.evaluate", {
    expression,
    awaitPromise: true,
    returnByValue: true,
    userGesture: true,
  });
  if (result.exceptionDetails) {
    console.error("exception:", result.exceptionDetails.exception?.description ?? result.exceptionDetails.text);
    process.exitCode = 1;
  } else {
    const value = result.result?.value;
    console.log(typeof value === "string" ? value : JSON.stringify(value, null, 2));
  }
} finally {
  ws.close();
}
