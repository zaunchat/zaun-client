// Relay-only uploads, keep, media hints and what an attachment says of itself, over a stand-in
// for the WebAssembly client (`node --test zaun/tests/js/*.test.mjs`).
import { test } from "node:test";
import assert from "node:assert/strict";
import { create } from "../../js/api.mjs";

const api = create({ RawClient: {}, SimplexClient: {} }, async () => {});
const { Attachment, Client, Message, Permissions } = api;

const COMMUNITY = "C".repeat(43);
const CHANNEL = "H".repeat(22);
const A = "A".repeat(22);

function fakeRaw() {
  const calls = [];
  const handlers = {};
  return {
    calls,
    handlers,
    on(name, f) {
      handlers[name] = f;
    },
    off() {},
    community: () => ({
      me: "ME",
      channels: {},
      roles: {},
      members: {},
      capabilities: ["frag"],
      attachments: { max_bytes: 100, file_servers: [], relay_ttl_s: 172_800, keep: true },
    }),
    checkEmbeds() {},
    async upload(community, channel, bytes, name, mime, options) {
      calls.push(["upload", name, options]);
      return A;
    },
    async sendMessageWith() {
      return { message_id: "M".repeat(22), sequence: 7, timestamp: 1000 };
    },
    async keepAttachment(community, channel, attachment) {
      calls.push(["keep", attachment]);
      return { ...record(), availability: "relay" };
    },
  };
}

function setup() {
  const raw = fakeRaw();
  const client = new Client(raw);
  return { raw, client, channel: client.community(COMMUNITY).channel(CHANNEL) };
}

const record = (more = {}) => ({
  attachment_id: A,
  name: "cat.png",
  size: 3,
  mime: "image/png",
  sha3_256: "x",
  availability: "relay",
  expires_at: 5_000,
  width: 640,
  height: 480,
  preview: "AQID",
  ...more,
});

test("files go up relay-only unless the post keeps them, each with its own hints", async () => {
  const { raw, channel } = setup();
  const cat = { name: "cat.png", data: new Uint8Array([1]), width: 2, height: 3, preview: new Uint8Array([9]) };
  await channel.send({ content: "a", files: [cat, { name: "b.txt", data: new Uint8Array([2]) }] });
  const [one, two] = raw.calls.filter((c) => c[0] === "upload");
  assert.equal(one[2].keep, false, "relay-only by default");
  assert.deepEqual([one[2].width, one[2].height, one[2].preview], [2, 3, cat.preview]);
  assert.equal(two[2].width, undefined, "hints belong to their own file");

  raw.calls.length = 0;
  await channel.send({ content: "b", files: [cat], keep: true });
  assert.equal(raw.calls[0][2].keep, true);
});

test("an attachment tells its availability, expiry and hints, and keep takes the new record", async () => {
  const { raw, channel } = setup();
  const m = new Message(channel, { message_id: "M".repeat(22), attachments: [record()] });
  const a = m.attachments.get(A);
  assert.equal(a.availability, "relay");
  assert.equal(a.expiresAt.getTime(), 5_000);
  assert.equal(a.isExpired(4_999), false);
  assert.equal(a.isExpired(5_000), true);
  assert.deepEqual([a.width, a.height, a.durationMs], [640, 480, null]);
  assert.deepEqual([...a.preview], [1, 2, 3], "base64url bytes");
  assert.ok(a instanceof Attachment);

  await a.keep();
  assert.deepEqual(raw.calls.at(-1), ["keep", A]);
  assert.ok(m.applyAttachmentUpdate(record({ availability: "stored", expires_at: undefined })));
  assert.equal(a.availability, "stored");
  assert.equal(a.expiresAt, null);
  assert.equal(a.isExpired(Number.MAX_SAFE_INTEGER), false, "a kept file never expires");
  assert.equal(m.applyAttachmentUpdate(record({ attachment_id: "B".repeat(22) })), false);
});

test("attachment updates and download progress become events; KeepFiles is bit 28", async () => {
  const { raw, client } = setup();
  const updates = [];
  const progress = [];
  client.on("attachmentUpdate", (u) => updates.push(u));
  client.on("downloadProgress", (p) => progress.push(p));
  const kept = record({ availability: "stored", expires_at: undefined });
  raw.handlers.update({ community: COMMUNITY, channel: CHANNEL, actor: null, type: "attachment.updated", event: kept });
  raw.handlers.update({ community: COMMUNITY, channel: null, actor: null, type: "attachment.updated", event: kept });
  assert.equal(updates.length, 2, "from the channel's stream and the member's alike");
  assert.equal(updates[0].channel.id, CHANNEL);
  assert.equal(updates[1].channel, null);
  assert.equal(updates[0].data.availability, "stored");
  raw.handlers.downloadProgress({ community: COMMUNITY, attachment: A, received: 30, total: 100 });
  assert.deepEqual([progress[0].attachment, progress[0].received, progress[0].total], [A, 30, 100]);
  assert.equal(Permissions.Flags.KeepFiles, 1n << 28n);
  const c = client.community(COMMUNITY);
  assert.deepEqual([c.relayTtlSeconds, c.keepsFiles], [172_800, true]);
});

test("onUploadProgress tells each file in turn: 0 as it starts, steps, then its size once", async () => {
  const { raw, channel } = setup();
  const log = [];
  raw.upload = async (community, ch, bytes, name, mime, options) => {
    log.push(["upload", name]);
    const n = bytes.byteLength;
    // The runtime's own steps: some repeated, backwards or at the ends, which the wrapper drops.
    for (const sent of [0, 2, 2, 1, Math.floor(n / 2), n - 1, n, n + 5]) options.onProgress?.(sent, n);
    return A;
  };
  const a = { name: "a.bin", data: new Uint8Array(10) };
  const b = { name: "b.bin", data: new Uint8Array(4) };
  const pic = { name: "p.png", data: new Uint8Array(6) };
  const embed = new api.EmbedBuilder().setTitle("t").setImage(pic);
  await channel.send({
    content: "x",
    files: [a, b, a],
    embeds: [embed],
    onUploadProgress: (p) => log.push([p.file, p.sent, p.total]),
  });
  assert.deepEqual(log, [
    [0, 0, 10], [2, 0, 10], ["upload", "a.bin"],
    [0, 2, 10], [2, 2, 10], [0, 5, 10], [2, 5, 10], [0, 9, 10], [2, 9, 10],
    [0, 10, 10], [2, 10, 10],
    [1, 0, 4], ["upload", "b.bin"], [1, 2, 4], [1, 3, 4], [1, 4, 4],
    [3, 0, 6], ["upload", "p.png"], [3, 2, 6], [3, 3, 6], [3, 5, 6], [3, 6, 6],
  ]);
});

test("a tiny file still tells its start and its end, and a throwing callback stops nothing", async () => {
  const { raw, channel } = setup();
  const seen = [];
  raw.upload = async () => A;
  const errors = [];
  const original = console.error;
  console.error = (...args) => errors.push(args);
  try {
    const m = await channel.send({
      files: [{ name: "t.txt", data: new Uint8Array(1) }],
      onUploadProgress: (p) => {
        seen.push([p.file, p.sent, p.total]);
        throw new Error("ui");
      },
    });
    assert.ok(m);
  } finally {
    console.error = original;
  }
  assert.deepEqual(seen, [[0, 0, 1], [0, 1, 1]]);
  assert.equal(errors.length, 2);
});
