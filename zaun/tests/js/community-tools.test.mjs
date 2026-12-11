import { test } from "node:test";
import assert from "node:assert/strict";
import { create } from "../../js/api.mjs";

const c = "C".repeat(43), ch = "H".repeat(22), me = "M".repeat(22), id = "I".repeat(22);
async function setup() {
  const calls = [], handlers = {};
  const data = { me, channels: {}, roles: {}, members: { [me]: { member_id: me } } };
  let answer = {};
  const raw = {
    on: (name, f) => { handlers[name] = f; },
    community: () => data,
    command: async (...args) => { calls.push(args); return answer; },
    checkEmbeds: (...args) => calls.push(["checkEmbeds", ...args]),
    upload: async (...args) => { calls.push(["upload", ...args]); return id; },
    sendMessageWith: async (...args) => { calls.push(["send", ...args]); return { message_id: id }; },
    setAvatar: async (...args) => { calls.push(["avatar", ...args]); },
    expressionBytes: async (...args) => { calls.push(["image", ...args]); return new Uint8Array([1]); },
  };
  const api = create({ RawClient: { start: async () => raw } }, async () => {});
  const client = await api.Client.start({});
  const community = client.community(c), channel = community.channel(ch);
  return { ...api, client, community, channel, calls, handlers, data, answer: (a) => { answer = a; } };
}

test("a link preview uploads its image after files and reports progress before sending one link embed", async () => {
  const f = await setup(), progress = [];
  const video = { kind: "youtube", id: "abcdefghijk" };
  const message = await f.channel.send({
    content: "https://youtube.com/watch?v=abcdefghijk",
    files: [{ name: "note.txt", data: new Uint8Array([1, 2]) }],
    linkPreview: { url: "https://youtube.com/watch?v=abcdefghijk", title: "Title", siteName: "YouTube", video,
      image: new Blob([new Uint8Array([3, 4, 5])], { type: "image/png" }), large: true },
    onUploadProgress: (p) => progress.push(p),
  });
  const uploads = f.calls.filter((a) => a[0] === "upload");
  assert.equal(uploads.length, 2);
  assert.equal(uploads[0][4], "note.txt");
  assert.equal(uploads[1][5], "image/png");
  assert.deepEqual(progress.map((p) => [p.file, p.sent, p.total]), [[0, 0, 2], [0, 2, 2], [1, 0, 3], [1, 3, 3]]);
  const embed = f.calls.at(-1)[3].embeds[0];
  assert.deepEqual(embed, { type: "link", url: "https://youtube.com/watch?v=abcdefghijk", title: "Title", site_name: "YouTube", video, large: true, image: id });
  assert.equal(message.embeds[0].type, "link");
  assert.equal(message.embeds[0].siteName, "YouTube");
  await assert.rejects(f.channel.send({ embeds: [{ title: "Other" }], linkPreview: { url: "https://a.test" } }), /one embed/);
  assert.throws(() => f.channel.sendPending({ linkPreview: { url: "https://a.test" } }), /outbox/);
});

test("pins wrap messages and pin state changes only after success", async () => {
  const f = await setup();
  f.answer({ pins: [{ pinned_at: 9, pinned_by: me, message: { message_id: id, pinned: true, kind: "pin", reference: ch } }], has_more: true });
  const page = await f.channel.pins({ before: 10, limit: 2 });
  const message = page.pins[0].message;
  assert.ok(message instanceof f.Message);
  assert.equal(message.reference, ch);
  assert.equal(message.kind, "pin");
  assert.ok(page.hasMore);
  await message.unpin();
  assert.equal(message.pinned, false);
  await message.pin();
  assert.equal(message.pinned, true);
  f.client.raw.command = async () => { throw { code: "FORBIDDEN", detail: "no pin permission" }; };
  await assert.rejects(message.unpin(), (e) => e.code === "FORBIDDEN");
  assert.equal(message.pinned, true);
});

test("management APIs preserve pagination, explicit null defaults, and rule patches", async () => {
  const f = await setup();
  await f.community.setCommandPermissions(id, null, [{ kind: "role", id: ch, allow: false }]);
  assert.deepEqual(f.calls.at(-1), [c, null, "command.permissions.update", { bot_id: id, command_id: null, overrides: [{ kind: "role", id: ch, allow: false }] }]);
  await f.community.automod.update(id, { enabled: false, exempt_channels: [] });
  assert.deepEqual(f.calls.at(-1)[3], { rule_id: id, enabled: false, exempt_channels: [] });
  f.answer({ rules: [{ rule_id: id }] });
  assert.deepEqual(await f.community.automod.list(), [{ rule_id: id }]);
  f.answer({ entries: [], next: "12" });
  assert.equal((await f.community.botLogs(id, { before: "14", limit: 2, level: "trace" })).next, "12");
  assert.deepEqual(f.calls.at(-1)[3], { bot_id: id, before: "14", limit: 2, level: "trace" });
  f.answer({ message_ids: [id] });
  assert.deepEqual(await f.channel.bulkDelete([id], "spam"), [id]);
});

test("avatar bytes and URLs use the shared image cache and null removes the avatar", async () => {
  const f = await setup(), member = f.community.member(me);
  assert.equal(await member.avatarBytes(), null);
  const avatar = { hash: "x".repeat(43), mime: "image/png", size: 1 };
  f.data.members[me].avatar = avatar;
  const url = await member.avatarUrl();
  assert.equal(await member.avatarUrl(), url);
  assert.equal(f.calls.filter((a) => a[0] === "image").length, 1);
  f.community.releaseExpressionUrls();
  await member.avatarUrl();
  assert.equal(f.calls.filter((a) => a[0] === "image").length, 2);
  await f.community.setAvatar(new Blob([new Uint8Array([8])], { type: "image/png" }));
  assert.deepEqual(f.calls.at(-1), ["avatar", c, new Uint8Array([8]), "image/png"]);
  await f.community.setAvatar(null);
  assert.deepEqual(f.calls.at(-1), ["avatar", c, null, null]);
  f.community.releaseExpressionUrls();
});

test("all host 0.8 events reach subscribers with their protocol bodies and voice flags", async () => {
  const f = await setup();
  for (const [type, name] of [["member.banned", "memberBanned"], ["member.unbanned", "memberUnbanned"],
    ["invite.created", "inviteCreated"], ["invite.used", "inviteUsed"], ["automod.rules_updated", "automodRulesUpdated"],
    ["automod.alert", "automodAlert"], ["command.permissions_updated", "commandPermissionsUpdated"]]) {
    let seen;
    f.client.on(name, (e) => { seen = e; });
    f.handlers.update({ community: c, channel: null, actor: me, type, event: { member_id: me } });
    assert.equal(seen.community.id, c);
    assert.equal(seen.actor.id, me);
    assert.deepEqual(seen.data, { member_id: me });
  }
  let pins, voice;
  f.client.on("pinsUpdated", (e) => { pins = e; });
  f.client.on("voiceStateUpdate", (e) => { voice = e; });
  f.handlers.update({ community: c, channel: ch, type: "channel.pins_updated", event: { message_id: id, pinned: true } });
  assert.equal(pins.channel.id, ch);
  f.handlers.update({ community: c, channel: ch, type: "voice.updated", event: { participant: { member_id: me, self_video: true, self_stream: true } } });
  assert.equal(voice.selfVideo, true);
  assert.equal(voice.selfStream, true);
});

test("host safety alerts keep their counts, expiry and null actor in both event APIs", async () => {
  const f = await setup();
  const raw = [], alerts = [];
  f.client.on("raw", (e) => raw.push(e));
  f.client.on("safetyAlert", (e) => alerts.push(e));
  for (const data of [
    { kind: "raid", count: 50, window_s: 600, until: 123456, suggestion: "lockdown" },
    { kind: "abuse", member_id: me, count: 2, window_s: 600, until: 234567 },
  ]) {
    f.handlers.update({ community: c, channel: null, actor: null, type: "safety.alert", event: data });
    assert.equal(alerts.at(-1).community.id, c);
    assert.equal(alerts.at(-1).channel, null);
    assert.equal(alerts.at(-1).actor, null);
    assert.deepEqual(alerts.at(-1).data, data);
    assert.deepEqual(raw.at(-1).event, data);
  }
  assert.equal(alerts.length, 2);
  assert.equal(raw.length, 2);
});
