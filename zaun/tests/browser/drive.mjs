// Runs one step of page.mjs in headless Chromium: starts server.ts (the package and a local
// tunnel), opens the page over the DevTools protocol, passes the step's config (read as one
// JSON line from stdin, since it holds an invitation: never in a URL or a log), and prints
// each `say` line. Exits 0 once the step says `done`.
//
//   CHROMIUM=/path/to/chromium node tests/browser/drive.mjs member < config.json
import { spawn } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import readline from "node:readline";

const step = process.argv[2];
const chromium = process.env.CHROMIUM;
if (!step || !chromium) throw new Error("usage: CHROMIUM=… node drive.mjs <step> < config.json");
const here = path.dirname(new URL(import.meta.url).pathname);
const stdin = readline.createInterface({ input: process.stdin })[Symbol.asyncIterator]();
const config = JSON.parse((await stdin.next()).value);

const lineOf = (stream, test) =>
  new Promise((resolve, reject) => {
    const r = readline.createInterface({ input: stream });
    r.on("line", (l) => {
      const m = test(l);
      if (m) resolve(m);
    });
    r.on("close", () => reject(new Error("ended before the line")));
  });

const server = spawn("bun", [path.join(here, "server.ts")], { stdio: ["ignore", "pipe", "inherit"] });
const port = Number(await lineOf(server.stdout, (l) => /^\d+$/.test(l) && l));
const profile = fs.mkdtempSync(path.join(os.tmpdir(), "zaun-chromium-"));
const browser = spawn(
  chromium,
  [
    "--headless=new",
    "--no-sandbox", // inside the test's user namespace
    "--no-first-run",
    "--disable-gpu",
    "--allow-loopback-in-peer-connection",
    "--use-fake-device-for-media-stream",
    "--use-fake-ui-for-media-stream",
    "--autoplay-policy=no-user-gesture-required",
    `--user-data-dir=${profile}`,
    "--remote-debugging-port=0",
    "about:blank",
  ],
  { stdio: ["ignore", "ignore", "pipe"] },
);
const devtools = await lineOf(browser.stderr, (l) => l.match(/DevTools listening on (ws:\/\/\S+)/)?.[1]);
const debugPort = new URL(devtools).port;
const quit = (code) => {
  browser.kill("SIGKILL");
  server.kill("SIGKILL");
  fs.rmSync(profile, { recursive: true, force: true });
  process.exit(code);
};

const target = await (await fetch(`http://127.0.0.1:${debugPort}/json/new?about:blank`, { method: "PUT" })).json();
const ws = new WebSocket(target.webSocketDebuggerUrl);
await new Promise((ok) => ws.addEventListener("open", ok, { once: true }));
let next = 0;
const waiting = new Map();
const cdp = (method, params = {}) =>
  new Promise((resolve, reject) => {
    const id = ++next;
    waiting.set(id, { resolve, reject });
    ws.send(JSON.stringify({ id, method, params }));
  });
let finished = false;
ws.addEventListener("message", (e) => {
  const m = JSON.parse(e.data);
  if (m.id && waiting.has(m.id)) {
    const w = waiting.get(m.id);
    waiting.delete(m.id);
    m.error ? w.reject(new Error(m.error.message)) : w.resolve(m.result);
  } else if (m.method === "Runtime.consoleAPICalled") {
    const text = m.params.args.map((a) => a.value ?? a.description ?? "").join(" ");
    if (text.startsWith("say: ")) {
      const line = text.slice(5);
      process.stdout.write(`${line}\n`);
      if (line === "done") finished = true;
      if (line.startsWith("failed")) quit(1);
    } else if (m.params.type === "error") {
      process.stderr.write(`page: ${text}\n`);
    }
  } else if (m.method === "Runtime.exceptionThrown") {
    process.stderr.write(`page: ${m.params.exceptionDetails.exception?.description ?? "exception"}\n`);
  }
});
await cdp("Runtime.enable");
await cdp("Page.enable");
await cdp("Page.navigate", { url: `http://127.0.0.1:${port}/tests/browser/page.html` });
for (let i = 0; i < 100; i++) {
  const r = await cdp("Runtime.evaluate", { expression: "window.ready === true", returnByValue: true });
  if (r.result.value) break;
  await new Promise((ok) => setTimeout(ok, 100));
}
config.tunnel = `ws://127.0.0.1:${port}/v1`;
const ran = cdp("Runtime.evaluate", {
  expression: `run(${JSON.stringify(step)}, ${JSON.stringify(config)})`,
  awaitPromise: true,
});
// Later lines on stdin go to the page's `hear`, for steps the test paces.
(async () => {
  for await (const line of stdin) {
    await cdp("Runtime.evaluate", { expression: `hear(${JSON.stringify(line)})` });
  }
})();
await ran;
quit(finished ? 0 : 1);
