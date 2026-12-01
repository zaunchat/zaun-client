// Runs one step of page.mjs in headless Chromium (over the DevTools protocol) or Firefox (over
// WebDriver BiDi): starts server.ts (the package and a local tunnel), opens the page, passes
// the step's config (read as one JSON line from stdin, since it holds an invitation: never in
// a URL or a log), and prints each `say` line. Exits 0 once the step says `done`.
//
//   CHROMIUM=/path/to/chromium node tests/browser/drive.mjs member < config.json
//   FIREFOX=/path/to/firefox node tests/browser/drive.mjs member < config.json
import { spawn } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import readline from "node:readline";

const step = process.argv[2];
const chromium = process.env.CHROMIUM;
const firefox = process.env.FIREFOX;
if (!step || !(chromium || firefox)) {
  throw new Error("usage: CHROMIUM=… (or FIREFOX=…) node drive.mjs <step> < config.json");
}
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
const profile = fs.mkdtempSync(path.join(os.tmpdir(), "zaun-browser-"));

let finished = false;
let browser;
const quit = (code) => {
  browser?.kill("SIGKILL");
  server.kill("SIGKILL");
  fs.rmSync(profile, { recursive: true, force: true });
  process.exit(code);
};
/** A console line from the page: `say:` lines go to the test, errors to stderr. */
const consoleLine = (text, isError) => {
  if (text.startsWith("say: ")) {
    const line = text.slice(5);
    process.stdout.write(`${line}\n`);
    if (line === "done") finished = true;
    if (line.startsWith("failed")) quit(1);
  } else if (isError) {
    process.stderr.write(`page: ${text}\n`);
  }
};

/** A JSON-over-WebSocket protocol session: `call(method, params)`, events to `onEvent`. */
async function session(url, onEvent) {
  const ws = new WebSocket(url);
  await new Promise((ok, no) => {
    ws.addEventListener("open", ok, { once: true });
    ws.addEventListener("error", no, { once: true });
  });
  let next = 0;
  const waiting = new Map();
  ws.addEventListener("message", (e) => {
    const m = JSON.parse(e.data);
    if (m.id && waiting.has(m.id)) {
      const w = waiting.get(m.id);
      waiting.delete(m.id);
      m.error ? w.reject(new Error(m.message ?? m.error.message ?? m.error)) : w.resolve(m.result);
    } else if (m.method) {
      onEvent(m.method, m.params);
    }
  });
  return (method, params = {}) =>
    new Promise((resolve, reject) => {
      const id = ++next;
      waiting.set(id, { resolve, reject });
      ws.send(JSON.stringify({ id, method, params }));
    });
}

/** Evaluates `expression` in the page; a boolean result's value, or nothing. */
let evaluate;
const pageUrl = `http://127.0.0.1:${port}/tests/browser/page.html`;

if (chromium) {
  browser = spawn(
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
  const target = await (await fetch(`http://127.0.0.1:${debugPort}/json/new?about:blank`, { method: "PUT" })).json();
  const cdp = await session(target.webSocketDebuggerUrl, (method, params) => {
    if (method === "Runtime.consoleAPICalled") {
      const text = params.args.map((a) => a.value ?? a.description ?? "").join(" ");
      consoleLine(text, params.type === "error");
    } else if (method === "Runtime.exceptionThrown") {
      process.stderr.write(`page: ${params.exceptionDetails.exception?.description ?? "exception"}\n`);
    }
  });
  await cdp("Runtime.enable");
  await cdp("Page.enable");
  await cdp("Page.navigate", { url: pageUrl });
  evaluate = async (expression, awaitPromise = false) => {
    const r = await cdp("Runtime.evaluate", { expression, awaitPromise, returnByValue: true });
    return r.result?.value;
  };
} else {
  // Firefox over WebDriver BiDi, with fake media and loopback ICE allowed.
  fs.writeFileSync(
    path.join(profile, "user.js"),
    [
      ["media.navigator.streams.fake", true],
      ["media.navigator.permission.disabled", true],
      ["media.autoplay.default", 0],
      ["media.autoplay.blocking_policy", 0],
      ["media.peerconnection.ice.loopback", true],
      ["media.peerconnection.ice.obfuscate_host_addresses", false],
      ["browser.shell.checkDefaultBrowser", false],
      ["datareporting.policy.dataSubmissionEnabled", false],
      ["toolkit.telemetry.enabled", false],
      ["app.update.enabled", false],
      ["remote.prefs.recommended", true],
    ]
      .map(([k, v]) => `user_pref(${JSON.stringify(k)}, ${JSON.stringify(v)});`)
      .join("\n"),
  );
  browser = spawn(firefox, ["--headless", "--no-remote", "--profile", profile, "--remote-debugging-port", "0"], {
    stdio: ["ignore", "ignore", "pipe"],
    env: { ...process.env, MOZ_DISABLE_CONTENT_SANDBOX: "1", MOZ_DISABLE_GMP_SANDBOX: "1", MOZ_DISABLE_RDD_SANDBOX: "1", MOZ_DISABLE_SOCKET_PROCESS_SANDBOX: "1" },
  });
  const bidiUrl = await lineOf(browser.stderr, (l) => l.match(/WebDriver BiDi listening on (ws:\/\/\S+)/)?.[1]);
  const bidi = await session(`${bidiUrl}/session`, (method, params) => {
    if (method === "log.entryAdded") consoleLine(params.text ?? "", params.level === "error");
  });
  await bidi("session.new", { capabilities: {} });
  await bidi("session.subscribe", { events: ["log.entryAdded"] });
  const { contexts } = await bidi("browsingContext.getTree", {});
  const context = contexts[0].context;
  await bidi("browsingContext.navigate", { context, url: pageUrl, wait: "complete" });
  evaluate = async (expression, awaitPromise = false) => {
    const r = await bidi("script.evaluate", { expression, target: { context }, awaitPromise });
    return r.result?.value;
  };
}

for (let i = 0; i < 100; i++) {
  if (await evaluate("window.ready === true")) break;
  await new Promise((ok) => setTimeout(ok, 100));
}
config.tunnel = `ws://127.0.0.1:${port}/v1`;
const ran = evaluate(`run(${JSON.stringify(step)}, ${JSON.stringify(config)})`, true);
// Later lines on stdin go to the page's `hear`, for steps the test paces.
(async () => {
  for await (const line of stdin) {
    await evaluate(`hear(${JSON.stringify(line)})`);
  }
})();
await ran;
quit(finished ? 0 : 1);
