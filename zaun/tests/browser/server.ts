// For the browser live tests only: serves zaun/ (the built package and these pages) and is a
// WebSocket-to-TCP tunnel with the same protocol as worker/ (first frame `{host, port}`,
// answer `{ok: true}`, then bytes both ways), limited to 127.0.0.1. Prints its port.
import { join, normalize } from "node:path";

const root = normalize(join(import.meta.dir, "..", ".."));

type Pipe = { sock?: import("bun").Socket; queue: Uint8Array[]; backlog: Uint8Array[] };

const server = Bun.serve<Pipe>({
  hostname: "127.0.0.1",
  port: 0,
  fetch(req, srv) {
    const url = new URL(req.url);
    if (url.pathname === "/v1") {
      return srv.upgrade(req, { data: { queue: [], backlog: [] } })
        ? undefined
        : new Response("expected a WebSocket upgrade\n", { status: 426 });
    }
    const path = normalize(join(root, decodeURIComponent(url.pathname)));
    if (!path.startsWith(`${root}/`)) return new Response("no\n", { status: 403 });
    const file = Bun.file(path);
    return file.exists().then((here) => (here ? new Response(file) : new Response("not found\n", { status: 404 })));
  },
  websocket: {
    message(ws, msg) {
      const p = ws.data;
      if (p.sock === undefined && p.queue.length === 0 && typeof msg === "string") {
        let hello: { host?: string; port?: number };
        try {
          hello = JSON.parse(msg);
        } catch {
          return ws.close(1008, "bad_request");
        }
        if (hello.host !== "127.0.0.1" || typeof hello.port !== "number") return ws.close(1008, "forbidden_host");
        p.queue.push(new Uint8Array(0)); // marks the hello as taken
        Bun.connect({
          hostname: hello.host,
          port: hello.port,
          socket: {
            open(s) {
              p.sock = s;
              ws.send(JSON.stringify({ ok: true }));
              for (const b of p.queue) write(p, b);
              p.queue = [];
            },
            data(_s, d) {
              ws.sendBinary(d);
            },
            drain() {
              const backlog = p.backlog;
              p.backlog = [];
              for (const b of backlog) write(p, b);
            },
            close() {
              ws.close();
            },
            error() {
              ws.close(1011, "upstream");
            },
          },
        }).catch(() => ws.close(1011, "connect_failed"));
        return;
      }
      const bytes = typeof msg === "string" ? new TextEncoder().encode(msg) : new Uint8Array(msg);
      if (p.sock === undefined) p.queue.push(bytes);
      else write(p, bytes);
    },
    close(ws) {
      ws.data.sock?.end();
    },
  },
});

function write(p: Pipe, bytes: Uint8Array) {
  if (bytes.length === 0) return;
  if (p.backlog.length > 0) return void p.backlog.push(bytes);
  const n = p.sock!.write(bytes);
  if (n < bytes.length) p.backlog.push(bytes.subarray(n));
}

console.log(server.port);
