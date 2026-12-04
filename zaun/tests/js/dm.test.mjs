// Direct messages in the JS API, over a fake raw client: the DM calls send the DM commands by
// name, and the cache's `dms` shapes community.dms, channel.isDM and channel.recipient.
import { test } from "node:test";
import assert from "node:assert/strict";
import { create } from "../../js/api.mjs";

const COMMUNITY = "C".repeat(43);
const ME = "M".repeat(22);
const BOT = "B".repeat(22);
const DM = "D".repeat(22);
const dmObject = { channel_id: DM, kind: { t: "dm" }, participants: [BOT, ME] };

function fakeRaw() {
  const sent = [];
  const data = { me: ME, channels: {}, members: {}, roles: {}, dms: {} };
  const rawClient = {
    on() {},
    community: () => data,
    command(community, channel, name, body) {
      sent.push({ community, channel, name, body });
      if (name === "dm.open") data.dms[DM] = dmObject;
      if (name === "dm.close") delete data.dms[DM];
      const answers = {
        "dm.open": dmObject,
        "dm.list": { channels: [dmObject] },
        "member.settings.get": { dms_from_bots: true },
        "member.settings.update": { dms_from_bots: body.dms_from_bots },
      };
      return Promise.resolve(answers[name] ?? {});
    },
  };
  const raw = { RawClient: { start: async () => rawClient } };
  return { raw, sent };
}

test("a bot opens a DM, sees it in the cache, and closes it", async () => {
  const { raw, sent } = fakeRaw();
  const api = create(raw, async () => {});
  const client = await api.Client.start({});
  const community = client.community(COMMUNITY);
  assert.equal(community.dms.length, 0);

  const channel = await community.member(BOT).dm();
  assert.deepEqual(sent.at(-1), { community: COMMUNITY, channel: null, name: "dm.open", body: { member_id: BOT } });
  assert.equal(channel.id, DM);
  assert.equal(channel.isDM, true);
  assert.equal(channel.recipient.id, BOT);
  assert.equal(community.dms.length, 1);

  await channel.closeDm();
  assert.equal(sent.at(-1).name, "dm.close");
  assert.deepEqual(sent.at(-1).body, { channel_id: DM });
  assert.equal(community.dms.length, 0);
});

test("the DM setting goes by member.settings", async () => {
  const { raw, sent } = fakeRaw();
  const api = create(raw, async () => {});
  const client = await api.Client.start({});
  const community = client.community(COMMUNITY);
  assert.deepEqual(await community.dmSettings(), { dms_from_bots: true });
  assert.deepEqual(await community.setDmsFromBots(false), { dms_from_bots: false });
  assert.deepEqual(sent.at(-1).body, { dms_from_bots: false });
  const listed = await community.fetchDms();
  assert.equal(listed[0].id, DM);
});
