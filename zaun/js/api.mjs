// zaun-client's JavaScript API, in the spirit of discord.js: a Client whose events carry
// objects (Community, Channel, Message, Member, Role, Attachment, VoiceConnection) that act
// for themselves. It sits on the WebAssembly module's RawClient, which takes ids.
//
//   const client = await Client.start({ key, relays });
//   client.on("messageCreate", (message) => {
//     if (message.content === "!ping") message.reply("pong");
//   });
//   const community = await client.join(invite, "Ping bot");
//   const lounge = community.channels.find((c) => c.name === "lounge");
//   const voice = await lounge.join({ track });

/** Builds the API over `raw` (the module's exports); `ready` loads the module first. */
export function create(raw, ready) {
  /** A Map with the helpers discord.js's Collection has. */
  class Collection extends Map {
    find(f) {
      for (const [k, v] of this) if (f(v, k, this)) return v;
      return undefined;
    }
    filter(f) {
      const out = new this.constructor.Plain();
      for (const [k, v] of this) if (f(v, k, this)) out.set(k, v);
      return out;
    }
    map(f) {
      return [...this].map(([k, v]) => f(v, k, this));
    }
    some(f) {
      return [...this].some(([k, v]) => f(v, k, this));
    }
    every(f) {
      return [...this].every(([k, v]) => f(v, k, this));
    }
    first() {
      return this.values().next().value;
    }
    toJSON() {
      return [...this.values()];
    }
  }
  Collection.Plain = Collection;

  /** What a call rejects with: `code` is lowercase for a local failure (`timeout`,
   * `closed`, …) or the host's own (`FORBIDDEN`, …), with the `command` it refused. */
  class ZaunError extends Error {
    constructor(e) {
      super(e?.detail ?? String(e));
      this.name = "ZaunError";
      this.code = e?.code ?? "unknown";
      if (e?.command) this.command = e.command;
      if (e?.body) this.body = e.body;
    }
  }
  const call = async (p) => {
    try {
      return await p;
    } catch (e) {
      throw e instanceof Error ? e : new ZaunError(e);
    }
  };

  const FLAGS = {
    ViewChannel: 0, ManageChannels: 1, ManageRoles: 2, ManageCommunity: 3, ViewAuditLog: 4,
    CreateInvite: 5, ManageInvites: 6, KickMembers: 7, BanMembers: 8, TimeoutMembers: 9,
    ManageWebhooks: 10, ManageEmojis: 11, Administrator: 12, ChangeNickname: 13,
    ManageNicknames: 14, ApproveMembers: 15, SendMessages: 16, ReadMessageHistory: 17,
    ManageMessages: 18, AttachFiles: 19, EmbedLinks: 20, AddReactions: 21, MentionEveryone: 22,
    CreateThreads: 23, ManageThreads: 24, SendMessagesInThreads: 25, BypassSlowmode: 26,
    Connect: 32, Speak: 33, Stream: 34, Video: 35, MuteMembers: 36, DeafenMembers: 37,
    MoveMembers: 38, ManageReports: 48, ManageSafety: 49,
  };
  /** Permission bits as a bigint: `Permissions.Flags.KickMembers | …`. */
  class Permissions {
    static Flags = Object.fromEntries(Object.entries(FLAGS).map(([k, b]) => [k, 1n << BigInt(b)]));
    static resolve(p) {
      if (typeof p === "bigint") return p;
      if (typeof p === "string") return BigInt(p);
      if (Array.isArray(p)) return p.reduce((a, f) => a | Permissions.resolve(f), 0n);
      if (p instanceof Permissions) return p.bitfield;
      return 0n;
    }
    constructor(bits) {
      this.bitfield = Permissions.resolve(bits ?? 0n);
    }
    /** Whether every bit of `flag` is set (Administrator counts as all). */
    has(flag) {
      const f = Permissions.resolve(flag);
      const admin = Permissions.Flags.Administrator;
      return (this.bitfield & f) === f || (this.bitfield & admin) === admin;
    }
    toArray() {
      return Object.entries(Permissions.Flags)
        .filter(([, b]) => (this.bitfield & b) === b)
        .map(([k]) => k);
    }
    toString() {
      return this.bitfield.toString();
    }
  }

  const date = (ms) => (ms == null ? null : new Date(Number(ms)));

  class Base {
    #client;
    constructor(client) {
      this.#client = client;
    }
    get client() {
      return this.#client;
    }
  }

  class Role extends Base {
    #seen;
    constructor(community, id, seen = null) {
      super(community.client);
      this.community = community;
      this.id = id;
      this.#seen = seen;
    }
    /** The cache's copy, or what this object was made from until the cache has it. */
    get data() {
      return this.community.data?.roles?.[this.id] ?? this.#seen;
    }
    get name() {
      return this.data?.name ?? "";
    }
    get color() {
      return this.data?.color ?? null;
    }
    get position() {
      return this.data?.position ?? 0;
    }
    get permissions() {
      return new Permissions(this.data?.permissions ?? "0");
    }
    async delete() {
      await call(this.client.raw.deleteRole(this.community.id, this.id));
    }
    toString() {
      return `@${this.name}`;
    }
  }

  class MemberRoles extends Collection {
    constructor(member) {
      super();
      this.member = member;
    }
    /** Gives the member `role` (a Role or its id). */
    async add(role) {
      const id = typeof role === "string" ? role : role.id;
      await call(this.member.client.raw.setRoles(this.member.community.id, this.member.id, [id], []));
    }
    /** Takes `role` away. */
    async remove(role) {
      const id = typeof role === "string" ? role : role.id;
      await call(this.member.client.raw.setRoles(this.member.community.id, this.member.id, [], [id]));
    }
  }
  MemberRoles.Plain = Collection;

  class Member extends Base {
    constructor(community, id) {
      super(community.client);
      this.community = community;
      this.id = id;
    }
    get data() {
      return this.community.data?.members?.[this.id] ?? null;
    }
    /** Whether the cache has this member (fetch the members for everyone). */
    get partial() {
      return this.data === null;
    }
    get displayName() {
      return this.data?.display_name ?? "";
    }
    get joinedAt() {
      return date(this.data?.joined_at);
    }
    get timedOutUntil() {
      return date(this.data?.timeout_until);
    }
    get isTimedOut() {
      const until = this.data?.timeout_until;
      return until != null && until > Date.now();
    }
    get roles() {
      const out = new MemberRoles(this);
      for (const id of this.data?.role_ids ?? []) out.set(id, new Role(this.community, id));
      return out;
    }
    /** This member is this client. */
    get isMe() {
      return this.community.data?.me === this.id;
    }
    /** What this member may do in the community, or in `channel`, as the cache sees it. */
    permissions(channel) {
      const id = channel ? (typeof channel === "string" ? channel : channel.id) : null;
      const p = this.client.raw.permissions(this.community.id, this.id, id);
      return new Permissions(p?.permissions ?? "0");
    }
    async kick(reason) {
      await call(this.client.raw.kick(this.community.id, this.id, reason ?? null));
    }
    async ban(reason) {
      await call(this.client.raw.ban(this.community.id, this.id, reason ?? null));
    }
    /** Times the member out for `ms` milliseconds, or lifts it with `null`. */
    async timeout(ms, reason) {
      const until = ms == null ? null : Date.now() + ms;
      await call(this.client.raw.timeout(this.community.id, this.id, until, reason ?? null));
    }
    /** The fingerprint of this member's key, to compare out of band. */
    fingerprint() {
      return this.client.raw.memberKeyFingerprint(this.community.id, this.id);
    }
    toString() {
      return this.displayName || this.id;
    }
  }

  class Attachment extends Base {
    constructor(message, data) {
      super(message.client);
      this.message = message;
      this.data = data;
      this.id = data.attachment_id;
      this.name = data.name;
      this.size = data.size;
      this.contentType = data.mime;
    }
    /** The file's bytes, checked against its size and hash. */
    async download() {
      const got = await call(
        this.client.raw.download(this.message.community.id, this.message.channel.id, this.data),
      );
      return got.bytes;
    }
  }

  class Message extends Base {
    constructor(channel, data) {
      super(channel.client);
      this.channel = channel;
      this.community = channel.community;
      this.id = data.id ?? data.message_id;
      this.content = data.content ?? "";
      this.authorId = data.author ?? data.author_id ?? null;
      this.sequence = data.sequence ?? null;
      this.createdAt = date(data.timestamp ?? data.created_at);
      this.editedAt = date(data.edited_at);
      this.replyTo = data.reply_to ?? null;
      this.attachments = new Collection();
      for (const a of data.attachments ?? []) this.attachments.set(a.attachment_id, new Attachment(this, a));
      this.reactions = data.reactions ?? [];
    }
    get author() {
      return this.authorId ? new Member(this.community, this.authorId) : null;
    }
    /** Whether this client wrote it. */
    get mine() {
      return this.authorId !== null && this.authorId === this.community.data?.me;
    }
    /** Answers this message in its channel. */
    reply(content) {
      return this.channel.send(typeof content === "string" ? { content, reply: this } : { ...content, reply: this });
    }
    async edit(content) {
      await call(this.client.raw.editMessage(this.community.id, this.channel.id, this.id, content));
      this.content = content;
      return this;
    }
    async delete() {
      await call(this.client.raw.deleteMessage(this.community.id, this.channel.id, this.id));
    }
    async react(emoji) {
      await call(this.client.raw.react(this.community.id, this.channel.id, this.id, emoji));
    }
    async unreact(emoji) {
      await call(this.client.raw.unreact(this.community.id, this.channel.id, this.id, emoji));
    }
    toString() {
      return this.content;
    }
  }

  class MessageManager extends Base {
    constructor(channel) {
      super(channel.client);
      this.channel = channel;
    }
    /** A page of the channel's messages, newest first: `{ before, limit }`. */
    async fetch({ before = null, limit = 50 } = {}) {
      const page = await call(
        this.client.raw.history(this.channel.community.id, this.channel.id, before, limit),
      );
      const out = new Collection();
      for (const m of page.messages) out.set(m.message_id, new Message(this.channel, m));
      return out;
    }
  }

  class Channel extends Base {
    #seen;
    constructor(community, id, seen = null) {
      super(community.client);
      this.community = community;
      this.id = id;
      this.#seen = seen;
    }
    /** The cache's copy, or what this object was made from until the cache has it. */
    get data() {
      return this.community.data?.channels?.[this.id] ?? this.#seen;
    }
    get name() {
      return this.data?.name ?? "";
    }
    /** `"text"`, `"announcement"`, `"voice"`, `"category"`, `"forum"` or `"stage"`. */
    get type() {
      return this.data?.kind?.t ?? "text";
    }
    get topic() {
      return this.data?.topic ?? null;
    }
    get position() {
      return this.data?.position ?? 0;
    }
    get parent() {
      const id = this.data?.parent_id;
      return id ? new Channel(this.community, id) : null;
    }
    isText() {
      return this.type === "text" || this.type === "announcement";
    }
    isVoice() {
      return this.type === "voice" || this.type === "stage";
    }
    isCategory() {
      return this.type === "category";
    }
    get messages() {
      return new MessageManager(this);
    }
    /** Who is in this voice channel now. */
    get members() {
      const out = new Collection();
      for (const p of this.data?.voice_participants ?? []) {
        out.set(p.member_id, new Member(this.community, p.member_id));
      }
      return out;
    }
    /**
     * Posts a message: a string, or `{ content, files, reply }` where each file is
     * `{ name, data, contentType? }` (`data` a Uint8Array) and `reply` a Message.
     */
    async send(options) {
      const o = typeof options === "string" ? { content: options } : options;
      const content = o.content ?? "";
      const raw = this.client.raw;
      const c = this.community.id;
      let sent;
      if (o.files?.length) {
        const ids = [];
        for (const f of o.files) {
          ids.push(await call(raw.upload(c, this.id, f.data, f.name, f.contentType ?? null)));
        }
        sent = await call(raw.sendWithAttachments(c, this.id, content, ids));
      } else if (o.reply) {
        sent = await call(raw.reply(c, this.id, o.reply.id ?? o.reply, content));
      } else {
        sent = await call(raw.sendMessage(c, this.id, content));
      }
      return new Message(this, {
        message_id: sent.message_id,
        sequence: sent.sequence,
        timestamp: sent.timestamp,
        content,
        author: this.community.data?.me,
        reply_to: o.reply ? (o.reply.id ?? o.reply) : null,
      });
    }
    /** Joins this voice channel; see VoiceConnection. `options`: `{ track, selfMute,
     * selfDeaf, allowDirect }`. */
    async join(options = {}) {
      if (!this.isVoice()) throw new ZaunError({ code: "voice", detail: "not a voice channel" });
      const v = await call(this.client.raw.joinVoice(this.community.id, this.id, options));
      return new VoiceConnection(this, v);
    }
    async delete() {
      await call(this.client.raw.deleteChannel(this.community.id, this.id));
    }
    toString() {
      return `#${this.name}`;
    }
  }

  class ChannelManager extends Collection {
    constructor(community) {
      super();
      this.community = community;
    }
    /** Makes a channel: `{ type = "text", parent }`. */
    async create(name, { type = "text", parent = null } = {}) {
      const p = parent ? (parent.id ?? parent) : null;
      const made = await call(this.community.client.raw.createChannel(this.community.id, name, type, p));
      this.community.client._fresh();
      return new Channel(this.community, made.channel_id, made);
    }
  }
  ChannelManager.Plain = Collection;

  class RoleManager extends Collection {
    constructor(community) {
      super();
      this.community = community;
    }
    /** Makes a role: `{ permissions }` (a bigint, flags, or a list of them). */
    async create(name, { permissions = 0n } = {}) {
      const bits = Permissions.resolve(permissions).toString();
      const made = await call(this.community.client.raw.createRole(this.community.id, name, bits));
      this.community.client._fresh();
      return new Role(this.community, made.role_id, made);
    }
  }
  RoleManager.Plain = Collection;

  class MemberManager extends Collection {
    constructor(community) {
      super();
      this.community = community;
    }
    /** Loads every member into the cache and answers them all. */
    async fetch() {
      await call(this.community.client.raw.fetchMembers(this.community.id));
      this.community.client._fresh();
      return this.community.members;
    }
  }
  MemberManager.Plain = Collection;

  class Community extends Base {
    constructor(client, id) {
      super(client);
      this.id = id;
    }
    /** The cache as plain data. */
    get data() {
      return this.client._snapshot(this.id);
    }
    get name() {
      return this.data?.name ?? "";
    }
    get description() {
      return this.data?.description ?? null;
    }
    get isOwner() {
      return this.data?.is_owner ?? false;
    }
    /** This client as a member. */
    get me() {
      const id = this.data?.me;
      return id ? new Member(this, id) : null;
    }
    get channels() {
      const out = new ChannelManager(this);
      const list = Object.values(this.data?.channels ?? {}).sort((a, b) => a.position - b.position);
      for (const c of list) out.set(c.channel_id, new Channel(this, c.channel_id));
      return out;
    }
    get roles() {
      const out = new RoleManager(this);
      const list = Object.values(this.data?.roles ?? {}).sort((a, b) => b.position - a.position);
      for (const r of list) out.set(r.role_id, new Role(this, r.role_id));
      return out;
    }
    /** The members the cache has; `members.fetch()` loads them all. */
    get members() {
      const out = new MemberManager(this);
      for (const id of Object.keys(this.data?.members ?? {})) out.set(id, new Member(this, id));
      return out;
    }
    /** The channel `id`, cached or not. */
    channel(id) {
      return new Channel(this, id);
    }
    /** The member `id`, cached or not. */
    member(id) {
      return new Member(this, id);
    }
    /** The role `id`, cached or not. */
    role(id) {
      return new Role(this, id);
    }
    /** Makes an invitation link: `{ maxUses = 0, expiresIn }` (seconds). A secret. */
    createInvite({ maxUses = 0, expiresIn = null } = {}) {
      return call(this.client.raw.createInvite(this.id, maxUses, expiresIn));
    }
    async leave() {
      await call(this.client.raw.leave(this.id));
    }
    toString() {
      return this.name;
    }
  }

  /** A voice stay: `on("track", ({ member, stream }))` to play someone, `setTrack` to send,
   * `mute`, `deafen`, `disconnect`. Every frame is sealed end to end in WebAssembly. */
  class VoiceConnection extends Base {
    #raw;
    #wrapped = new Map();
    constructor(channel, raw) {
      super(channel.client);
      this.channel = channel;
      this.community = channel.community;
      this.#raw = raw;
    }
    get canSend() {
      return this.#raw.canSend;
    }
    stats() {
      return this.#raw.stats();
    }
    /** `joined`, `updated`, `left`, `connected`, `track`, `rekeyed`, `keyChanged`, `ended`,
     * `warning`; `member` fields are Member objects. */
    on(name, f) {
      const g = (e) => {
        const ev = e && typeof e === "object" ? { ...e } : e;
        if (ev && typeof ev.member === "string") ev.member = new Member(this.community, ev.member);
        if (ev && typeof ev.member_id === "string") ev.member = new Member(this.community, ev.member_id);
        f(ev);
      };
      this.#wrapped.set(f, g);
      this.#raw.on(name, g);
      return this;
    }
    off(name, f) {
      const g = this.#wrapped.get(f);
      if (g) this.#raw.off(name, g);
      return this;
    }
    setTrack(track) {
      this.#raw.setTrack(track ?? null);
    }
    async mute(on = true) {
      await call(this.#raw.setSelf(on, null));
    }
    async unmute() {
      await this.mute(false);
    }
    async deafen(on = true) {
      await call(this.#raw.setSelf(null, on));
    }
    async undeafen() {
      await this.deafen(false);
    }
    async disconnect() {
      await call(this.#raw.leave());
    }
  }

  /** What `update` events of the protocol are called here. */
  const UPDATES = {
    "message.updated": "messageUpdate",
    "message.deleted": "messageDelete",
    "messages.bulk_deleted": "messageDeleteBulk",
    "reaction.added": "messageReactionAdd",
    "reaction.removed": "messageReactionRemove",
    "community.updated": "communityUpdate",
    "channel.created": "channelCreate",
    "channel.updated": "channelUpdate",
    "channel.deleted": "channelDelete",
    "role.created": "roleCreate",
    "role.updated": "roleUpdate",
    "role.deleted": "roleDelete",
    "member.joined": "memberAdd",
    "member.updated": "memberUpdate",
    "member.roles_updated": "memberUpdate",
    "member.timed_out": "memberUpdate",
    "member.left": "memberRemove",
    "voice.joined": "voiceStateUpdate",
    "voice.updated": "voiceStateUpdate",
    "voice.left": "voiceStateUpdate",
  };

  class Client {
    #raw;
    #handlers = new Map();
    #snapshots = new Map();

    /**
     * Starts a client: `key` (the store's passphrase), `name`, `relays`, `tunnel` (in a
     * browser), `snapshot` and `changes` (a saved store), `commandTimeout`, `joinTimeout`.
     * Saved communities reconnect by themselves and each says `ready`.
     */
    static async start(options = {}) {
      await ready();
      return new Client(await call(raw.RawClient.start(options)));
    }

    constructor(rawClient) {
      this.#raw = rawClient;
      const on = (name, f) => rawClient.on(name, (v) => {
        this._fresh();
        f(v);
      });
      on("ready", ({ community }) => this.#emit("ready", this.community(community)));
      on("message", (m) => {
        const channel = new Channel(this.community(m.community), m.channel);
        this.#emit("messageCreate", new Message(channel, m));
      });
      on("update", (u) => this.#update(u));
      on("removed", ({ community, reason }) => this.#emit("communityDelete", this.community(community), reason));
      on("moving", ({ community, host }) => this.#emit("communityMoving", this.community(community), host));
      on("moved", ({ community, host }) => this.#emit("communityMoved", this.community(community), host));
      on("moveRefused", ({ community, code }) => this.#emit("communityMoveRefused", this.community(community), code));
      on("disconnected", ({ community }) => this.#emit("disconnect", this.community(community)));
      for (const name of ["offline", "online", "warning"]) on(name, (v) => this.#emit(name, v));
    }

    /** The WebAssembly client underneath, which takes ids. */
    get raw() {
      return this.#raw;
    }
    /** The SimpleX client underneath. */
    get simplex() {
      return this.#raw.simplex;
    }

    /** The communities this client is connected to. */
    get communities() {
      const out = new Collection();
      for (const id of this.#raw.communities()) out.set(id, new Community(this, id));
      return out;
    }

    /** The community `id`, connected or not. */
    community(id) {
      return new Community(this, id);
    }

    /** The communities kept in the store, known as soon as `start` resolves. */
    get saved() {
      const out = new Collection();
      for (const id of this.#raw.saved()) out.set(id, new Community(this, id));
      return out;
    }

    /** Joins with an invitation link and resolves with the community once it is ready. */
    async join(invite, displayName) {
      const ready = this.#nextReady();
      const id = await call(this.#raw.join(invite, displayName ?? "Member"));
      await ready(id);
      return this.community(id);
    }

    /** Creates a community on a host (`host`: its address, `hostKey`: what `zaun-host id`
     * prints) as its owner, and resolves with it once it is ready. */
    async createCommunity({ host, hostKey, name, displayName }) {
      const ready = this.#nextReady();
      const id = await call(this.#raw.createCommunity(host, hostKey, name, displayName ?? "Owner"));
      await ready(id);
      return this.community(id);
    }

    /** Listens for `name`: `ready`, `messageCreate`, `messageUpdate`, `messageDelete`,
     * `messageDeleteBulk`, `messageReactionAdd`, `messageReactionRemove`, `channelCreate`,
     * `channelUpdate`, `channelDelete`, `roleCreate`, `roleUpdate`, `roleDelete`, `memberAdd`,
     * `memberUpdate`, `memberRemove`, `communityUpdate`, `communityDelete`,
     * `voiceStateUpdate`, `communityMoving`, `communityMoved`, `communityMoveRefused`,
     * `disconnect`, `offline`, `online`, `warning`, `change` (save the store) and `raw`. */
    on(name, f) {
      if (name === "change") {
        this.#raw.on("change", f);
        return this;
      }
      if (!this.#handlers.has(name)) this.#handlers.set(name, []);
      this.#handlers.get(name).push({ f, once: false });
      return this;
    }
    /** Listens once; the promise resolves with the first argument. */
    once(name, f) {
      return new Promise((resolve) => {
        if (!this.#handlers.has(name)) this.#handlers.set(name, []);
        this.#handlers.get(name).push({
          f: (...args) => {
            f?.(...args);
            resolve(args[0]);
          },
          once: true,
        });
      });
    }
    off(name, f) {
      if (name === "change") this.#raw.off("change", f);
      const list = this.#handlers.get(name);
      if (list) this.#handlers.set(name, list.filter((h) => h.f !== f));
      return this;
    }

    /** The whole store, sealed, for `Client.start({ snapshot })`. */
    save() {
      return this.#raw.save();
    }
    /** What changed since the last save, sealed, for `Client.start({ snapshot, changes })`. */
    saveChanges() {
      return this.#raw.saveChanges();
    }
    /** Closes everything; a voice stay ends at once. */
    async close() {
      await this.#raw.close();
    }

    #emit(name, ...args) {
      const list = this.#handlers.get(name);
      if (!list?.length) return;
      this.#handlers.set(name, list.filter((h) => !h.once));
      for (const h of list) {
        try {
          h.f(...args);
        } catch (e) {
          console.error(`zaun-client: a "${name}" handler threw`, e);
        }
      }
    }

    #nextReady() {
      const waiting = [];
      const seen = new Set();
      const f = (c) => {
        seen.add(c.id);
        for (const w of waiting) if (w.id === c.id) w.done();
      };
      this.on("ready", f);
      return (id) =>
        new Promise((done) => {
          const finish = () => {
            this.off("ready", f);
            done();
          };
          if (seen.has(id)) return finish();
          waiting.push({ id, done: finish });
        });
    }

    #update(u) {
      const community = this.community(u.community);
      const e = u.event ?? {};
      const name = UPDATES[u.type];
      const actor = u.actor ? new Member(community, u.actor) : null;
      const channel = u.channel ? new Channel(community, u.channel) : null;
      this.#emit("raw", u);
      if (!name) return;
      switch (name) {
        case "messageUpdate":
          return this.#emit(name, new Message(channel, { ...e, author: u.actor }));
        case "messageDelete":
          return this.#emit(name, new Message(channel, e), actor);
        case "messageDeleteBulk":
          return this.#emit(name, e.message_ids.map((id) => new Message(channel, { message_id: id })), channel);
        case "messageReactionAdd":
        case "messageReactionRemove":
          return this.#emit(
            name,
            { emoji: e.emoji, message: new Message(channel, { message_id: e.message_id }) },
            new Member(community, e.member_id),
          );
        case "channelCreate":
          // The channel's fields, flattened, with `reason` when it became visible.
          return this.#emit(name, new Channel(community, e.channel_id, e));
        case "channelUpdate":
          return this.#emit(name, new Channel(community, e.channel_id, e));
        case "channelDelete":
          return this.#emit(name, new Channel(community, e.channel_id));
        case "roleCreate":
        case "roleUpdate":
          return this.#emit(name, new Role(community, e.role_id, e));
        case "roleDelete":
          return this.#emit(name, new Role(community, e.role_id));
        case "memberAdd":
        case "memberUpdate":
        case "memberRemove":
          return this.#emit(name, new Member(community, e.member_id ?? u.actor), e.reason ?? null);
        case "communityUpdate":
          return this.#emit(name, community);
        case "voiceStateUpdate": {
          const p = e.participant ?? e;
          return this.#emit(name, {
            member: new Member(community, p.member_id),
            channel: e.channel_id ? new Channel(community, e.channel_id) : channel,
            joined: u.type === "voice.joined",
            left: u.type === "voice.left",
            selfMute: p.self_mute ?? false,
            selfDeaf: p.self_deaf ?? false,
            serverMute: p.server_mute ?? false,
            serverDeaf: p.server_deaf ?? false,
          });
        }
        default:
          return undefined;
      }
    }

    /** Forgets the cache copies, after anything that may have changed them. */
    _fresh() {
      this.#snapshots.clear();
    }
    _snapshot(id) {
      if (!this.#snapshots.has(id)) this.#snapshots.set(id, this.#raw.community(id));
      return this.#snapshots.get(id);
    }
  }

  return {
    Client,
    Community,
    Channel,
    Message,
    Member,
    Role,
    Attachment,
    VoiceConnection,
    Collection,
    Permissions,
    ZaunError,
    RawClient: raw.RawClient,
    SimplexClient: raw.SimplexClient,
  };
}
