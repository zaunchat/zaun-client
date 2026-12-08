// Host 0.8 management APIs; bodies retain the protocol's snake_case fields.
export function withCommunityTools({ Community, Channel, Message, Member, call, bytesOf, fileOf, typeOf, now }) {
  const command = (c, channel, name, body) => call(c.client.raw.command(c.id, channel, name, body));
  Community.prototype.commandPermissions = async function (botId) {
    return (await command(this, null, "command.permissions.get", { bot_id: botId })).permissions;
  };
  Community.prototype.setCommandPermissions = function (botId, commandId, overrides) {
    return command(this, null, "command.permissions.update", { bot_id: botId, command_id: commandId, overrides });
  };
  Community.prototype.botLogs = function (botId, { before, limit, level } = {}) {
    return command(this, null, "bot.logs", { bot_id: botId, before, limit, level });
  };
  Object.defineProperty(Community.prototype, "automod", {
    get() {
      return {
        list: async () => (await command(this, null, "automod.rules.list", {})).rules,
        create: (rule) => command(this, null, "automod.rules.create", rule),
        update: (id, patch) => command(this, null, "automod.rules.update", { ...patch, rule_id: id }),
        delete: async (id) => { await command(this, null, "automod.rules.delete", { rule_id: id }); },
      };
    },
  });
  Channel.prototype.pins = async function ({ before, limit } = {}) {
    const page = await command(this.community, this.id, "channel.pins", { channel_id: this.id, before, limit });
    return { pins: page.pins.map((p) => ({ ...p, message: new Message(this, p.message) })), hasMore: page.has_more };
  };
  Channel.prototype.bulkDelete = async function (ids, reason) {
    const body = { message_ids: ids.map((m) => typeof m === "string" ? m : m.id), reason };
    return (await command(this.community, this.id, "message.bulk_delete", body)).message_ids;
  };
  for (const [method, pinned] of [["pin", true], ["unpin", false]]) {
    Message.prototype[method] = async function () {
      await command(this.community, this.channel.id, `message.${method}`, { message_id: this.id });
      this.pinned = pinned;
      return this;
    };
  }
  Community.prototype.setAvatar = async function (file) {
    if (file == null) return call(this.client.raw.setAvatar(this.id, null, null));
    const f = fileOf(file);
    return call(this.client.raw.setAvatar(this.id, await bytesOf(f.data), typeOf(f)));
  };
  Community.prototype.prepareAvatarImage = function (bytes, mime) {
    return now(() => this.client.raw.prepareAvatarImage(bytes, mime));
  };
  Object.defineProperty(Member.prototype, "avatar", { get() { return this.data?.avatar ?? null; } });
  Member.prototype.resetAvatar = async function (reason) {
    return command(this.community, null, "member.avatar.reset", { member_id: this.id, reason });
  };
  // Expression fetches and their bounded byte cache also serve avatar hashes.
  Community.prototype.avatarBytes = function (avatar) {
    return this.expressionBytes(typeof avatar === "string" ? avatar : avatar.hash);
  };
  Member.prototype.avatarBytes = function () {
    return this.avatar ? this.community.avatarBytes(this.avatar) : Promise.resolve(null);
  };
  Member.prototype.avatarUrl = function () {
    const a = this.avatar;
    return a ? this.community.expressionUrl({ sha3_256: a.hash, mime: a.mime }) : Promise.resolve(null);
  };
}
