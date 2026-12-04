// Direct messages with bots: private channels between one bot and one member, relayed by
// the host. Adds DM calls to the api.mjs classes (as discord.js has them: member.send,
// channel.isDMBased) and the dmCreate / dmDelete events.

/** Patches the classes of one `create()` API; `call` turns a raw promise into the API's. */
export function withDms({ Community, Channel, Member, call }) {
  const command = (community, name, body) =>
    call(community.client.raw.command(community.id, null, name, body));

  Object.defineProperty(Community.prototype, "dms", {
    /** This member's open DMs, from the cache. */
    get() {
      return Object.keys(this.data?.dms ?? {}).map((id) => new Channel(this, id));
    },
  });
  /** Reloads the open DMs from the host. */
  Community.prototype.fetchDms = async function () {
    const { channels } = await command(this, "dm.list", {});
    this.client._fresh();
    return channels.map((c) => new Channel(this, c.channel_id, c));
  };
  /** `{ dms_from_bots }`: whether bots may open DMs with this member. */
  Community.prototype.dmSettings = function () {
    return command(this, "member.settings.get", {});
  };
  Community.prototype.setDmsFromBots = function (allow) {
    return command(this, "member.settings.update", { dms_from_bots: allow });
  };

  /** The DM with this member, opened if needed. */
  Member.prototype.dm = async function () {
    const dm = await command(this.community, "dm.open", { member_id: this.id });
    this.client._fresh();
    return new Channel(this.community, dm.channel_id, dm);
  };
  /** Sends this member a direct message. */
  Member.prototype.send = async function (options) {
    return (await this.dm()).send(options);
  };

  Object.defineProperty(Channel.prototype, "isDM", {
    /** A direct message, not a community channel. */
    get() {
      return this.community.data?.dms?.[this.id] != null || this.data?.kind?.t === "dm";
    },
  });
  Object.defineProperty(Channel.prototype, "recipient", {
    /** The other participant of a DM, or null. */
    get() {
      const dm = this.community.data?.dms?.[this.id] ?? (this.data?.kind?.t === "dm" ? this.data : null);
      if (!dm) return null;
      const me = this.community.data?.me;
      const other = dm.participants.find((p) => p !== me) ?? me;
      return new Member(this.community, other);
    },
  });
  /** Closes a DM for this member. */
  Channel.prototype.closeDm = async function () {
    await command(this.community, "dm.close", { channel_id: this.id });
    this.client._fresh();
  };
}

/** The raw DM events as API events: `dmCreate(channel, recipient)`, `dmDelete(channel)`. */
export function dmEvents(on, client, { Channel, Member }) {
  on("dmCreated", ({ community, dm }) => {
    const c = client.community(community);
    const me = c.data?.me;
    const other = dm.participants.find((p) => p !== me) ?? me;
    client._emitDm("dmCreate", new Channel(c, dm.channel_id, dm), new Member(c, other));
  });
  on("dmClosed", ({ community, channel }) => {
    client._emitDm("dmDelete", new Channel(client.community(community), channel));
  });
}
