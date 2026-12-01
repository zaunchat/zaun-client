// EmbedBuilder and how a post or an edit with embeds is shaped, over a stand-in for the
// WebAssembly client that records its calls (`node --test zaun/tests/js/*.test.mjs`).
import { test } from "node:test";
import assert from "node:assert/strict";
import { create } from "../../js/api.mjs";

const api = create({ RawClient: {}, SimplexClient: {} }, async () => {});
const { Client, EmbedBuilder, Embed, Message, ZaunError } = api;

const COMMUNITY = "C".repeat(43);
const CHANNEL = "H".repeat(22);
const id = (n) => `${n}`.padStart(22, "U");

/** A RawClient that answers from memory and records what it was asked. */
function fakeRaw({ capabilities = ["frag", "embeds"] } = {}) {
  const calls = [];
  let uploads = 0;
  return {
    calls,
    on() {},
    off() {},
    community: () => ({ me: "ME", channels: {}, roles: {}, members: {}, capabilities }),
    checkEmbeds(community, embeds) {
      calls.push(["checkEmbeds", embeds]);
      if (!capabilities.includes("embeds")) {
        throw { code: "unsupported", detail: "the host does not support embeds" };
      }
    },
    async upload(community, channel, bytes, name, mime) {
      calls.push(["upload", name, mime, bytes]);
      uploads += 1;
      return id(uploads);
    },
    async sendMessageWith(community, channel, body) {
      calls.push(["send", body]);
      return { message_id: "M".repeat(22), sequence: 7, timestamp: 1000 };
    },
    async editMessageWith(community, channel, message, edit) {
      calls.push(["edit", message, edit]);
      return { sequence: 8 };
    },
  };
}

function setup(options) {
  const raw = fakeRaw(options);
  const client = new Client(raw);
  return { raw, channel: client.community(COMMUNITY).channel(CHANNEL) };
}

const png = (name = "cat.png") => ({ name, data: new Uint8Array([1, 2, 3]) });
const of = (raw, kind) => raw.calls.filter((c) => c[0] === kind);

test("the builder's setters write the protocol's fields", () => {
  const e = new EmbedBuilder()
    .setTitle("Release")
    .setURL("https://example.com/r")
    .setDescription("Notes")
    .setColor("#5865F2")
    .setTimestamp(new Date(1_700_000_000_000))
    .setAuthor({ name: "Bot", url: "https://example.com", icon: "A".repeat(22) })
    .setFooter({ text: "zaun" })
    .addFields({ name: "Fixes", value: 12, inline: true }, [{ name: "Features", value: "3" }])
    .spliceFields(1, 0, { name: "Mid", value: "m" });
  assert.deepEqual(e.toJSON(), {
    title: "Release",
    url: "https://example.com/r",
    description: "Notes",
    color: 0x5865f2,
    timestamp: 1_700_000_000_000,
    author: { name: "Bot", url: "https://example.com", icon: "A".repeat(22) },
    footer: { text: "zaun" },
    fields: [
      { name: "Fixes", value: "12", inline: true },
      { name: "Mid", value: "m", inline: false },
      { name: "Features", value: "3", inline: false },
    ],
  });
  assert.equal(new EmbedBuilder().setColor([255, 0, 1]).data.color, 0xff0001);
  assert.equal(new EmbedBuilder().setColor(0x123456).setColor(null).data.color, undefined);
  assert.equal(new EmbedBuilder().setTitle("t").setTitle(null).data.title, undefined);
  assert.ok(Math.abs(new EmbedBuilder().setTimestamp().data.timestamp - Date.now()) < 5000);
  assert.throws(() => new EmbedBuilder().setColor("nope"), (e) => e.code === "bad_argument");
  assert.throws(() => new EmbedBuilder().setColor(0x1000000), (e) => e.code === "bad_argument");
  // A copy does not share its data.
  const copy = EmbedBuilder.from(e).setTitle("Other");
  assert.equal(e.data.title, "Release");
  assert.equal(copy.data.fields.length, 3);
});

test("a picture is a file or an attachment, never a URL", () => {
  for (const url of ["https://example.com/cat.png", "http://x/y.png", "data:image/png;base64,AA"]) {
    assert.throws(() => new EmbedBuilder().setImage(url), (e) => e instanceof ZaunError && e.code === "bad_argument", url);
  }
  assert.throws(() => new EmbedBuilder().setAuthor({ name: "a", iconURL: "https://x/a.png" }), (e) => e.code === "bad_argument");
  assert.throws(() => new EmbedBuilder().setFooter({ text: "f", iconURL: "https://x/a.png" }), (e) => e.code === "bad_argument");
  assert.throws(() => new EmbedBuilder().setThumbnail(42), (e) => e.code === "bad_argument");
  // An attachment id goes straight into the embed; a file waits for its upload.
  const b = new EmbedBuilder().setTitle("t").setThumbnail("A".repeat(22)).setImage(png());
  assert.equal(b.toJSON().thumbnail, "A".repeat(22));
  assert.equal(b.toJSON().image, undefined);
  assert.equal(b.setImage(null).toJSON().image, undefined);
});

test("a post uploads each file and picture once and names them all", async () => {
  const { raw, channel } = setup();
  const cat = png("cat.png");
  const logo = new Blob([new Uint8Array([9])], { type: "image/webp" });
  const report = { name: "report.pdf", data: new Uint8Array([4]).buffer };
  const embed = new EmbedBuilder()
    .setTitle("Weather")
    .setImage(cat)
    .setThumbnail("attachment://cat.png")
    .setAuthor({ name: "Bot", icon: logo })
    .setFooter({ text: "f", icon: "Z".repeat(22) });
  const reply = new Message(channel, { message_id: "R".repeat(22), content: "q" });
  const sent = await channel.send({ content: "Today", embeds: [embed], files: [cat, report], reply });

  const uploads = of(raw, "upload");
  assert.deepEqual(uploads.map((u) => u[1]), ["cat.png", "report.pdf", "file"], "the cat once");
  assert.deepEqual(uploads[2][2], "image/webp", "a Blob's own type");
  assert.ok(uploads.every((u) => u[3] instanceof Uint8Array), "ArrayBuffers and Blobs become bytes");
  const [check] = of(raw, "checkEmbeds");
  assert.equal(check[1][0].image, "A".repeat(22), "checked with a stand-in before any upload");
  assert.equal(raw.calls[0][0], "checkEmbeds");
  const [[, body]] = of(raw, "send");
  assert.deepEqual(body, {
    content: "Today",
    embeds: [
      {
        title: "Weather",
        image: id(1),
        thumbnail: id(1),
        author: { name: "Bot", icon: id(3) },
        footer: { text: "f", icon: "Z".repeat(22) },
      },
    ],
    attachments: [id(1), id(2), id(3), "Z".repeat(22)],
    reply_to: "R".repeat(22),
  });
  assert.equal(sent.id, "M".repeat(22));
  assert.equal(sent.replyTo, "R".repeat(22));
  assert.ok(sent.embeds[0] instanceof Embed);
  assert.equal(sent.embeds[0].title, "Weather");
});

test("text alone, an embed alone, and a reply keep their shape", async () => {
  const { raw, channel } = setup();
  await channel.send("hi");
  await channel.send(new EmbedBuilder().setDescription("only an embed"));
  const m = new Message(channel, { message_id: "R".repeat(22), content: "q" });
  await m.reply({ embeds: [{ title: "plain data works too" }] });
  const bodies = of(raw, "send").map((c) => c[1]);
  assert.deepEqual(bodies, [
    { content: "hi" },
    { content: "", embeds: [{ description: "only an embed" }] },
    { content: "", embeds: [{ title: "plain data works too" }], reply_to: "R".repeat(22) },
  ]);
  assert.equal(of(raw, "upload").length, 0);
  assert.equal(of(raw, "checkEmbeds").length, 2, "only posts with embeds are checked");
});

test("a broken post is refused before anything is uploaded", async () => {
  const { raw, channel } = setup();
  const svg = { name: "logo.svg", data: new Uint8Array([1]) };
  await assert.rejects(
    channel.send({ embeds: [new EmbedBuilder().setTitle("t").setImage(svg)], files: [png()] }),
    (e) => e.code === "bad_argument" && /embeds\.image/.test(e.message),
  );
  const pdf = { name: "x.bin", data: new Uint8Array([1]), contentType: "application/pdf" };
  await assert.rejects(channel.send({ embeds: [new EmbedBuilder().setTitle("t").setThumbnail(pdf)] }), (e) => e.code === "bad_argument");
  await assert.rejects(
    channel.send({ embeds: [new EmbedBuilder().setTitle("t").setImage("attachment://none.png")] }),
    (e) => e.code === "bad_argument" && /none\.png/.test(e.message),
  );
  const eleven = Array.from({ length: 11 }, (_, i) => png(`${i}.png`));
  await assert.rejects(channel.send({ content: "x", files: eleven }), (e) => e.code === "bad_argument");
  await assert.rejects(channel.send({ content: "x", files: [{ name: "n", data: "text" }] }), (e) => e.code === "bad_argument");
  assert.equal(of(raw, "upload").length, 0);
  assert.equal(of(raw, "send").length, 0);
});

test("a host without embeds is refused locally, and nothing is uploaded", async () => {
  const { raw, channel } = setup({ capabilities: ["frag"] });
  await assert.rejects(
    channel.send({ embeds: [new EmbedBuilder().setTitle("t").setImage(png())] }),
    (e) => e instanceof ZaunError && e.code === "unsupported",
  );
  assert.equal(of(raw, "upload").length, 0);
  assert.equal(of(raw, "send").length, 0);
  await channel.send({ content: "text still goes", files: [png()] });
  assert.equal(of(raw, "send").length, 1);
});

test("an edit keeps the text it is not given and finds pictures among the attachments", async () => {
  const { raw, channel } = setup();
  const cat = { attachment_id: "A".repeat(22), name: "cat.png", size: 3, mime: "image/png" };
  const m = new Message(channel, {
    message_id: "M".repeat(22),
    content: "old",
    attachments: [cat],
    embeds: [{ title: "before", image: cat.attachment_id }],
  });
  assert.equal(m.embeds[0].image, m.attachments.get(cat.attachment_id), "a picture is its attachment");
  assert.equal(m.embeds[0].title, "before");

  await m.edit({ embeds: [new EmbedBuilder().setTitle("after").setImage("attachment://cat.png")] });
  await m.edit({ embeds: [new EmbedBuilder().setTitle("again").setThumbnail(m.attachments.first())] });
  await m.edit("new text");
  await m.edit({ embeds: [] });
  const edits = of(raw, "edit").map((c) => c[2]);
  assert.deepEqual(edits, [
    { content: "old", embeds: [{ title: "after", image: "A".repeat(22) }] },
    { content: "old", embeds: [{ title: "again", thumbnail: "A".repeat(22) }] },
    { content: "new text" },
    { content: "new text", embeds: [] },
  ]);
  assert.equal(m.content, "new text");
  assert.deepEqual(m.embeds, []);

  await assert.rejects(
    m.edit({ embeds: [new EmbedBuilder().setTitle("t").setImage(png())] }),
    (e) => e.code === "bad_argument" && /uploads nothing/.test(e.message),
  );
  const partial = new Message(channel, { message_id: "P".repeat(22), partial: true });
  assert.equal(partial.embeds, null, "an event that did not say");
  await assert.rejects(partial.edit({ embeds: [] }), (e) => e.code === "bad_argument");
  await partial.edit({ content: "known", embeds: [] });
  assert.equal(of(raw, "edit").length, 5);
});

test("an edit's event tells unchanged embeds from removed ones", () => {
  const { channel } = setup();
  const unchanged = new Message(channel, { message_id: "M".repeat(22), content: "x", partial: true });
  const removed = new Message(channel, { message_id: "M".repeat(22), content: "x", embeds: [], partial: true });
  const changed = new Message(channel, { message_id: "M".repeat(22), embeds: [{ title: "t", color: 255 }], partial: true });
  assert.equal(unchanged.embeds, null);
  assert.deepEqual(removed.embeds, []);
  assert.equal(changed.embeds[0].hexColor, "#0000ff");
  assert.equal(changed.embeds[0].image, null);
  assert.deepEqual(changed.embeds[0].toJSON(), { title: "t", color: 255 });
});
