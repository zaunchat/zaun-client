// zaun-client's JavaScript API: a Client whose events carry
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

import * as ui from "./components.mjs";
import { withCommunityTools } from "./community-tools.mjs";
// DM: direct messages with bots.
import { dmEvents, withDms } from "./dm.mjs";
import { emojiMarkup, findEmoji, stickerIdsFor, withExpressions } from "./expressions.mjs";
import * as mention from "./mentions.mjs";
import { registryApi } from "./registry.mjs";
import { searchBody, utf16Ranges } from "./search.mjs";

const { mentionsBody } = mention;

/** Builds the API over `raw` (the module's exports); `ready` loads the module first, and
 * `prepareVoice` (when given) readies the runtime's voice transport before a first join. */
export function create(raw, ready, prepareVoice = async () => {}) {
  /** A Map with array-like helpers (`find`, `filter`, `map`, …). */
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
      super(e?.detail ?? String(e), { cause: e });
      this.name = "ZaunError";
      this.code = e?.code ?? "unknown";
      if (e?.command) this.command = e.command;
      if (e?.body) this.body = e.body;
      if (e?.reason !== undefined) this.reason = e.reason;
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
    UseApplicationCommands: 27, KeepFiles: 28, PinMessages: 29, ManageBots: 30,
    Connect: 32, Speak: 33, Stream: 34, Video: 35, MuteMembers: 36, DeafenMembers: 37,
    MoveMembers: 38, ManageReports: 48, ManageSafety: 49,
  };
  /** Bits `Administrator` does not imply: only the owner grants them (permissions.md H6). */
  const OWNER_GRANTED = 1n << 30n;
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
    /** Whether every bit of `flag` is set. Administrator counts as all but ManageBots, which
     * only the owner gives and which an administrator holds only when a role gives it. */
    has(flag) {
      const f = Permissions.resolve(flag);
      if ((this.bitfield & f) === f) return true;
      const admin = Permissions.Flags.Administrator;
      return (this.bitfield & admin) === admin && (f & OWNER_GRANTED & ~this.bitfield) === 0n;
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
  /** Bytes of base64url text (an attachment's `preview`); `null` for none or bad text. */
  function fromB64url(text) {
    if (typeof text !== "string" || !text) return null;
    try {
      const plain = atob(text.replace(/-/g, "+").replace(/_/g, "/"));
      return Uint8Array.from(plain, (c) => c.charCodeAt(0));
    } catch {
      return null;
    }
  }

  const bad = (detail) => new ZaunError({ code: "bad_argument", detail });
  /** Runs a synchronous raw call, turning what it throws into a ZaunError. */
  const now = (f) => {
    try {
      return f();
    } catch (e) {
      throw e instanceof Error ? e : new ZaunError(e);
    }
  };
  const isBlob = (v) => typeof Blob !== "undefined" && v instanceof Blob;
  /** `bot.install` / `bot.update`'s `source`: the uploaded catalog and history (attachment
   * ids) and the catalog's signature text; absent when not given. */
  const sourceOf = (s) =>
    s == null ? undefined : { catalog: s.catalog, signature: s.signature, history: s.history ?? undefined };

  /** A file's bytes: a Uint8Array, an ArrayBuffer, another view, or a Blob. */
  async function bytesOf(data) {
    if (data instanceof Uint8Array) return data;
    if (data instanceof ArrayBuffer) return new Uint8Array(data);
    if (ArrayBuffer.isView(data)) return new Uint8Array(data.buffer, data.byteOffset, data.byteLength);
    if (isBlob(data)) return new Uint8Array(await data.arrayBuffer());
    throw bad("a file's data is a Uint8Array, an ArrayBuffer or a Blob");
  }

  /** A file to upload: `{ name, data, contentType?, width?, height?, durationMs?, preview? }`,
   * or a Blob/File (its own name and type). `source` is what was given, so the same file named
   * twice is uploaded once. The media hints are the application's (a ThumbHash `preview` it
   * computed); they go up with the file for readers' placeholders. */
  function fileOf(f) {
    if (isBlob(f)) return { name: f.name || "file", data: f, contentType: f.type || null, source: f };
    if (f && typeof f === "object" && "data" in f) {
      const { width, height, durationMs, preview } = f;
      return {
        name: f.name || "file",
        data: f.data,
        contentType: f.contentType ?? null,
        hints: { width, height, durationMs, preview },
        source: f,
      };
    }
    throw bad("a file is { name, data, contentType? } or a Blob");
  }

  /** The media type a file is uploaded with: its own, or one guessed from its name as the
   * client does (`guess_mime`). */
  const IMAGE_TYPES = { png: "image/png", jpg: "image/jpeg", jpeg: "image/jpeg", gif: "image/gif", webp: "image/webp", svg: "image/svg+xml" };
  const typeOf = (f) => f.contentType || IMAGE_TYPES[/\.([^.]+)$/.exec(f.name)?.[1]?.toLowerCase()] || "application/octet-stream";
  /** Hosts show embed pictures that load nothing else: images, but not SVG. */
  const isPicture = (type) => /^image\//i.test(type) && !/^image\/svg/i.test(type);

  /** The embed fields that hold a picture, as the protocol names them. */
  const SLOTS = ["image", "thumbnail", "author.icon", "footer.icon"];
  const getSlot = (d, slot) => (slot.includes(".") ? d[slot.split(".")[0]]?.icon : d[slot]);
  function setSlot(d, slot, id) {
    const [owner] = slot.split(".");
    if (!slot.includes(".")) {
      if (id == null) delete d[slot];
      else d[slot] = id;
    } else if (d[owner]) {
      if (id == null) delete d[owner].icon;
      else d[owner].icon = id;
    }
  }

  /** What a picture names: `{ id }` for an attachment (an Attachment, or its id), `{ name }`
   * for `"attachment://name"` (a file of the same message), `{ file }` for a file to upload.
   * Never a URL: nothing is ever fetched from a third party. */
  function pictureOf(p) {
    if (p instanceof Attachment) return { id: p.id };
    if (typeof p === "string") {
      if (p.startsWith("attachment://")) return { name: p.slice("attachment://".length) };
      if (/^[a-z][a-z0-9+.-]*:/i.test(p)) {
        throw bad("an embed's picture is a file or an attachment, never a URL");
      }
      return { id: p };
    }
    return { file: fileOf(p) };
  }

  /** A rich embed, built with chained setters: `new EmbedBuilder().setTitle("…").addFields(…)`.
   * A picture (`setImage`, `setThumbnail`, an author's or footer's `icon`) is a file
   * (`{ name, data, contentType? }` or a Blob), `"attachment://name"` for one of the
   * message's `files`, or an Attachment: it goes up as one of the message's attachments. */
  class EmbedBuilder {
    #pictures = new Map();
    constructor(data = {}) {
      const plain = data instanceof Embed ? data.data : data;
      this.data = JSON.parse(JSON.stringify(plain ?? {}));
    }
    /** A builder from an embed (an Embed, a builder or its data), to send again or change. */
    static from(other) {
      const b = new EmbedBuilder(other instanceof EmbedBuilder ? other.data : other);
      if (other instanceof EmbedBuilder) for (const [k, v] of other.#pictures) b.#pictures.set(k, v);
      return b;
    }
    /** The pictures still to upload or to find by name, by slot. */
    static _pictures(b) {
      return b.#pictures;
    }
    #text(key, v) {
      if (v == null) delete this.data[key];
      else this.data[key] = String(v);
      return this;
    }
    #picture(slot, p) {
      this.#pictures.delete(slot);
      setSlot(this.data, slot, null);
      if (p == null) return this;
      const ref = pictureOf(p);
      if (ref.id) setSlot(this.data, slot, ref.id);
      else this.#pictures.set(slot, ref);
      return this;
    }
    setTitle(title) {
      return this.#text("title", title);
    }
    setDescription(description) {
      return this.#text("description", description);
    }
    /** The title's link (`https://` only); a reader opens it by choice. */
    setURL(url) {
      return this.#text("url", url);
    }
    /** `0xRRGGBB`, `"#RRGGBB"`, `[r, g, b]`, or `null`. */
    setColor(color) {
      if (color == null) {
        delete this.data.color;
        return this;
      }
      let n = color;
      if (typeof color === "string") n = Number.parseInt(color.replace(/^#/, ""), 16);
      else if (Array.isArray(color)) n = (color[0] << 16) | (color[1] << 8) | color[2];
      if (!Number.isInteger(n) || n < 0 || n > 0xffffff) throw bad("a colour is 0x000000–0xFFFFFF");
      this.data.color = n;
      return this;
    }
    /** A time it shows: a Date or ms (now when not given), `null` for none. */
    setTimestamp(time = Date.now()) {
      if (time == null) delete this.data.timestamp;
      else this.data.timestamp = Math.trunc(time instanceof Date ? time.getTime() : Number(time));
      return this;
    }
    /** `{ name, url?, icon? }`, or `null`. */
    setAuthor(author) {
      this.#pictures.delete("author.icon");
      if (author == null) {
        delete this.data.author;
        return this;
      }
      if (author.iconURL) throw bad("an embed's icon is a file or an attachment (`icon`), never a URL");
      this.data.author = { name: String(author.name) };
      if (author.url != null) this.data.author.url = String(author.url);
      return this.#picture("author.icon", author.icon);
    }
    /** `{ text, icon? }`, or `null`. */
    setFooter(footer) {
      this.#pictures.delete("footer.icon");
      if (footer == null) {
        delete this.data.footer;
        return this;
      }
      if (footer.iconURL) throw bad("an embed's icon is a file or an attachment (`icon`), never a URL");
      this.data.footer = { text: String(footer.text) };
      return this.#picture("footer.icon", footer.icon);
    }
    /** The large picture, or `null`. */
    setImage(picture) {
      return this.#picture("image", picture);
    }
    /** The small picture in the corner, or `null`. */
    setThumbnail(picture) {
      return this.#picture("thumbnail", picture);
    }
    /** Adds fields: `{ name, value, inline? }`, given one by one or as arrays. */
    addFields(...fields) {
      this.data.fields = [...(this.data.fields ?? []), ...fields.flat().map(field)];
      return this;
    }
    setFields(...fields) {
      this.data.fields = fields.flat().map(field);
      return this;
    }
    spliceFields(index, deleteCount, ...fields) {
      const list = [...(this.data.fields ?? [])];
      list.splice(index, deleteCount, ...fields.flat().map(field));
      this.data.fields = list;
      return this;
    }
    /** The embed as the protocol has it; pictures still to upload are not in it yet. */
    toJSON() {
      return JSON.parse(JSON.stringify(this.data));
    }
  }
  const field = (f) => ({ name: String(f.name), value: String(f.value), inline: Boolean(f.inline) });

  /** What a message sends: text, embeds, files, and the message it answers. */
  function messageOptions(options) {
    if (typeof options === "string") return { content: options };
    if (options instanceof EmbedBuilder) return { embeds: [options] };
    return options ?? {};
  }

  /** Everything a post or an edit sends, checked before anything is uploaded: each file
   * once (`uploads`), and each embed's data with the upload each picture waits for.
   * `attachments` is the message's own (an edit), whose pictures are found by name and
   * which uploads nothing. Each upload names the `files` it stands for (`numbers`, for
   * `onUploadProgress`): its indexes in `files`, or for an embed picture none of them is, the
   * next number after them. */
  function plan(o, attachments = null) {
    const uploads = [];
    const add = (f) => {
      const i = uploads.findIndex((u) => u.source === f.source);
      if (i >= 0) return i;
      uploads.push({ ...f, numbers: [] });
      return uploads.length - 1;
    };
    if (attachments && o.files?.length) throw bad("an edit uploads nothing; post the files anew");
    const files = o.files ?? [];
    files.forEach((f, n) => uploads[add(fileOf(f))].numbers.push(n));
    let extra = files.length;
    const ids = new Set();
    const inputs = [...(o.embeds ?? [])];
    if (o.linkPreview != null) {
      if (inputs.length) throw bad("linkPreview is the message's one embed; omit embeds");
      const { url, title, description, siteName, color, image, large, video } = o.linkPreview;
      const b = new EmbedBuilder({ type: "link", url, title, description, site_name: siteName, color, large, video });
      if (image != null) b.setImage(image);
      inputs.push(b);
    }
    const embeds = inputs.map((e) => {
      const b = e instanceof EmbedBuilder ? e : new EmbedBuilder(e);
      const data = b.toJSON();
      const waits = [];
      for (const [slot, ref] of EmbedBuilder._pictures(b)) {
        if (ref.name !== undefined && attachments) {
          const a = attachments.find((x) => x.name === ref.name);
          if (!a) throw bad(`embeds.${slot}: attachment://${ref.name} is not one of the message's attachments`);
          setSlot(data, slot, a.id);
          continue;
        }
        if (attachments) throw bad(`embeds.${slot}: an edit uploads nothing; give one of the message's attachments`);
        const i = ref.name !== undefined ? uploads.findIndex((u) => u.name === ref.name) : add(ref.file);
        if (i < 0) throw bad(`embeds.${slot}: attachment://${ref.name} names none of the message's files`);
        if (!uploads[i].numbers.length) uploads[i].numbers.push(extra++);
        if (!isPicture(typeOf(uploads[i]))) {
          throw bad(`embeds.${slot}: ${uploads[i].name} is not a PNG, JPEG, GIF or WebP picture`);
        }
        waits.push([slot, i]);
      }
      for (const slot of SLOTS) if (getSlot(data, slot)) ids.add(getSlot(data, slot));
      return { data, waits };
    });
    if (!attachments && uploads.length + ids.size > 10) {
      throw bad("attachments: at most 10 files and pictures in all");
    }
    return { uploads, embeds };
  }

  /** `onUploadProgress` for one upload standing for files `numbers` of `total` bytes: `start`
   * (`sent: 0`) before it goes, `end` (`sent: total`) once it is up, and `step` passes on the
   * upload's own steps in between, only ever further. A callback that throws does not stop
   * the post. */
  function uploadProgress(callback, numbers, total) {
    const tell = (sent) => {
      if (typeof callback !== "function") return;
      for (const file of numbers) {
        try {
          callback({ file, sent, total });
        } catch (e) {
          console.error("zaun-client: onUploadProgress threw", e);
        }
      }
    };
    let last = 0;
    const step = (sent) => {
      if (sent > last && sent < total) tell((last = sent));
    };
    return {
      start: () => tell(0),
      end: () => tell(total),
      step: typeof callback === "function" ? step : undefined,
    };
  }

  /** The embeds with each waiting picture's id: `ids[i]` is `uploads[i]`'s. */
  const fill = (embeds, ids) =>
    embeds.map(({ data, waits }) => {
      const d = JSON.parse(JSON.stringify(data));
      for (const [slot, i] of waits) setSlot(d, slot, ids[i]);
      return d;
    });
  /** A well-formed attachment id standing in for a picture not uploaded yet. */
  const PLACEHOLDER = "A".repeat(22);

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
    /** The bot whose managed role this is (only `bot.grant` changes it). */
    get managedBy() {
      return this.data?.managed_by ?? null;
    }
    async delete() {
      await call(this.client.raw.deleteRole(this.community.id, this.id));
    }
    /** The text that shows a mention of this role, `<@&id>`. */
    mention() {
      return mention.roleMention(this.id);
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
      return this.community.client._member(this.community.id, this.id);
    }
    /** Whether the cache has this member (`community.members.fetchById` loads it). */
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
    /** presence: `{ status, activity }` as everyone sees it (`offline` when unknown). */
    get presence() {
      const p = this.community.client._presences(this.community.id)?.[this.id];
      return { status: p?.status?.t ?? "offline", activity: p?.activity ?? null };
    }
    /** Their custom status text, if set. */
    get statusText() {
      return this.data?.status_text ?? null;
    }
    /** Their custom status emoji, if set. */
    get statusEmoji() {
      return this.data?.status_emoji ?? null;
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
    /** The bot this member is, if it is one. */
    get botId() {
      return this.data?.bot_id ?? null;
    }
    get isBot() {
      return this.botId !== null;
    }
    /** Whether this member may use bot `command` in `channel`, as the cache sees it. */
    canUse(command, channel) {
      const p = this.permissions(channel);
      if (!p.has(Permissions.Flags.ViewChannel | Permissions.Flags.UseApplicationCommands)) return false;
      const need = command.default_member_permissions;
      if (need == null) return true;
      const owner = this.isMe && this.community.isOwner;
      return BigInt(need) === 0n ? owner : owner || p.has(BigInt(need));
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
    /** The text that shows a mention of this member, `<@id>` (it notifies only when the
     * message also names the member in `mentions`). */
    mention() {
      return mention.userMention(this.id);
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
    /** How the host holds it: `"stored"` (kept for good), `"relay"` (on the file servers until
     * `expiresAt`), `"expired"`, `"removed"` or `"failed"`. */
    get availability() {
      return this.data.availability ?? "stored";
    }
    /** A relay-only attachment's end; `null` for a kept one. */
    get expiresAt() {
      return date(this.data.expires_at);
    }
    /** Whether it expired (at `now`, ms or a Date; this moment by default). */
    isExpired(now = Date.now()) {
      if (this.availability === "expired") return true;
      const at = this.data.expires_at;
      return this.availability === "relay" && at != null && Number(now) >= Number(at);
    }
    /** The uploader's media hints, for a placeholder only (never checked against the bytes;
     * use the decoded file's own size once it loads): pixels, length in ms, and `preview`, a
     * ThumbHash's bytes to decode with a ThumbHash library. */
    get width() {
      return this.data.width ?? null;
    }
    get height() {
      return this.data.height ?? null;
    }
    get durationMs() {
      return this.data.duration_ms ?? null;
    }
    get preview() {
      return fromB64url(this.data.preview);
    }
    /** Keeps this relay-only attachment on the host for good (`KEEP_FILES`), and takes the
     * host's record of it (`relay` while the host fetches it). `attachmentUpdate` follows
     * with it `stored`, for everyone who reads the channel. */
    async keep() {
      const m = this.message;
      const data = await call(this.client.raw.keepAttachment(m.community.id, m.channel.id, this.id));
      this.data = data;
      return this;
    }
    /** The file's bytes, checked against its size and hash. */
    async download() {
      const got = await call(
        this.client.raw.download(this.message.community.id, this.message.channel.id, this.data),
      );
      return got.bytes;
    }
    /** The file to read while it downloads (WebAssembly in a browser, Node.js or Bun), once
     * its first chunk is here. Close it when done. */
    async open() {
      const raw = await call(
        this.client.raw.openAttachment(this.message.community.id, this.message.channel.id, this.data),
      );
      return new AttachmentReader(this, raw);
    }
  }

  /** An attachment read while it downloads (`Attachment.open()`). Every byte a read gives
   * comes from a chunk checked against the file's description; `verified()` settles once the
   * whole file's size and SHA3-256 were checked against the attachment's. */
  class AttachmentReader {
    constructor(attachment, raw) {
      this.attachment = attachment;
      this.raw = raw;
      this.size = raw.size;
    }
    /** Up to `length` bytes from `offset` (fewer past what is downloaded, none at the end). */
    read(offset, length, signal) {
      return call(this.raw.read(offset, length, signal));
    }
    /** Resolves once the whole file was checked; rejects (`mismatch`) when it does not match. */
    verified() {
      return call(this.raw.verified());
    }
    /** Encrypted bytes fetched so far, and of the whole file. */
    progress() {
      return this.raw.progress();
    }
    close() {
      this.raw.close();
    }
  }

  /** An embed on a message, as received. A picture is one of the message's attachments
   * (`null` when this object does not have them, as for an edit's event); `data` has the
   * protocol's fields, ids included. */
  class Embed {
    constructor(message, data) {
      this.message = message;
      this.data = data;
    }
    get title() {
      return this.data.title ?? null;
    }
    get description() {
      return this.data.description ?? null;
    }
    get url() {
      return this.data.url ?? null;
    }
    get color() {
      return this.data.color ?? null;
    }
    get type() { return this.data.type ?? "rich"; }
    get siteName() { return this.data.site_name ?? null; }
    get large() { return this.data.large ?? false; }
    get video() { return this.data.video ?? null; }
    get hexColor() {
      return this.data.color == null ? null : `#${this.data.color.toString(16).padStart(6, "0")}`;
    }
    get timestamp() {
      return date(this.data.timestamp);
    }
    get fields() {
      return (this.data.fields ?? []).map(field);
    }
    #attachment(id) {
      return id ? (this.message.attachments.get(id) ?? null) : null;
    }
    get author() {
      const a = this.data.author;
      return a ? { name: a.name, url: a.url ?? null, icon: this.#attachment(a.icon) } : null;
    }
    get footer() {
      const f = this.data.footer;
      return f ? { text: f.text, icon: this.#attachment(f.icon) } : null;
    }
    get image() {
      return this.#attachment(this.data.image);
    }
    get thumbnail() {
      return this.#attachment(this.data.thumbnail);
    }
    toJSON() {
      return this.data;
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
      this.kind = data.kind ?? "default";
      this.reference = data.reference ?? null;
      this.pinned = data.pinned ?? false;
      this.attachments = new Collection();
      for (const a of data.attachments ?? []) this.attachments.set(a.attachment_id, new Attachment(this, a));
      this.reactions = data.reactions ?? [];
      /** Sticker ids, in order (`stickers` resolves them; a deleted one is null). */
      this.stickerIds = data.sticker_ids ?? [];
      /** Known only by what an event said (no history is kept): its id, and for an edit its
       * new text and author. It still acts: reply, edit, delete, react. */
      this.partial = data.partial ?? false;
      /** Its embeds; on a partial message `null` when the event did not say (an edit that
       * left them as they were). */
      this.embeds =
        data.embeds == null && this.partial ? null : (data.embeds ?? []).map((e) => new Embed(this, e));
      /** A bot's buttons, selects and layout (plain wire objects; `type` is ComponentType). */
      this.components = data.components ?? (this.partial ? null : []);
      /** MessageFlags bits. */
      this.flags = data.flags ?? 0;
      /** The interaction a bot's reply answers: `{ interaction_id, type, name?, member_id }`. */
      this.interaction = data.interaction_metadata ?? null;
      /** Who it mentions, as the host honoured them (MessageMentions); on a partial message
       * `null` when the event did not say. */
      this.mentions =
        data.mentions == null && this.partial ? null : new MessageMentions(this, data.mentions);
    }
    /** Takes an attachment's new record (`attachmentUpdate`'s) when it is one of this
     * message's; answers whether it was. */
    applyAttachmentUpdate(data) {
      const a = this.attachments.get(data?.attachment_id);
      if (!a) return false;
      a.data = data;
      return true;
    }
    /** A deferred bot reply still "thinking…". */
    get loading() {
      return (this.flags & ui.MessageFlags.Loading) !== 0;
    }
    /** Sent with SuppressNotifications: its mentions notify nobody. */
    get silent() {
      return (this.flags & ui.MessageFlags.SuppressNotifications) !== 0;
    }
    /** Whether it mentions this client's member: by id, by one of its roles, or @everyone. */
    get mentionsMe() {
      const me = this.community.data?.me;
      return Boolean(me && this.mentions?.has(me));
    }
    /** Clicks a button, or chooses `values` in a select, of this (bot) message; resolves
     * with the interaction id. The bot's answer arrives as events. */
    click(customId, values) {
      return this.channel.click(this.id, customId, values);
    }
    get author() {
      return this.authorId ? new Member(this.community, this.authorId) : null;
    }
    /** Whether this client wrote it. */
    get mine() {
      return this.authorId !== null && this.authorId === this.community.data?.me;
    }
    /** Answers this message in its channel: text, an EmbedBuilder, or `{ content, embeds,
     * files }`. */
    reply(options) {
      return this.channel.send({ ...messageOptions(options), reply: this });
    }
    /** Edits this message (one of this member's): new text, or `{ content?, embeds?,
     * mentions?, allowedMentions? }`. Text not given stays (a partial message needs it);
     * `embeds` replaces them all (`[]` removes them), and their pictures must be attachments
     * the message has (an Attachment, its id, or `"attachment://name"`). With neither
     * `mentions` nor `allowedMentions` the mentions stay; with either, they are named as
     * `send` names them (`allowedMentions` reads the text the message is left with) and
     * replace them all. */
    async edit(options) {
      const o = messageOptions(options);
      let content = o.content;
      if (content == null) {
        if (this.partial) throw bad("a partial message's text is not known; give `content`");
        content = this.content;
      }
      const edit = { content };
      if (o.embeds != null) edit.embeds = fill(plan(o, [...this.attachments.values()]).embeds, []);
      const mentions = mentionsBody(o, content, bad);
      if (mentions) edit.mentions = mentions;
      if (edit.embeds?.length) now(() => this.client.raw.checkEmbeds(this.community.id, edit.embeds));
      await call(this.client.raw.editMessageWith(this.community.id, this.channel.id, this.id, edit));
      this.content = content;
      if (edit.embeds) this.embeds = edit.embeds.map((e) => new Embed(this, e));
      // As asked; `messageUpdate` says which the host kept.
      if (mentions) this.mentions = new MessageMentions(this, mentions);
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
    /** A page of the channel's messages, oldest first: `{ before, limit }` the newest below
     * `before` (or of all), `{ after, limit }` the oldest above `after`. */
    async fetch({ before = null, after = null, limit = 50 } = {}) {
      const page = await call(
        this.client.raw.history(this.channel.community.id, this.channel.id, before, limit, after),
      );
      const out = new Collection();
      for (const m of page.messages) out.set(m.message_id, new Message(this.channel, m));
      return out;
    }
    /** About `limit` (2–100) messages around sequence `sequence`, to open the channel at it
     * (a search hit, a reply): `{ messages, hasMoreBefore, hasMoreAfter, floor, found }`,
     * `messages` oldest first. Read on with `fetch({ before: first.sequence })` and
     * `fetch({ after: last.sequence })`. `found` is false for a deleted message or one at or
     * below the member's floor; the window then starts at the oldest it may read. */
    async around(sequence, limit = 50) {
      const w = await call(
        this.client.raw.historyAround(this.channel.community.id, this.channel.id, sequence, limit),
      );
      const messages = new Collection();
      for (const m of w.messages) messages.set(m.message_id, new Message(this.channel, m));
      return {
        messages,
        hasMoreBefore: w.has_more_before,
        hasMoreAfter: w.has_more_after,
        floor: w.floor,
        found: w.found,
      };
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
    async #interact(type, data) {
      const body = { type, data };
      const r = await call(this.client.raw.command(this.community.id, this.id, "interaction.create", body));
      return r.interaction_id;
    }
    /** Runs bot command `command` (an object from `community.commands`, its id, or a slash
     * command's name such as `"help"`) here with
     * `options` (`[{ name, type, value }]`); `target` is the member or message a user or
     * message command acts on. Resolves with the interaction id; the answer comes as events. */
    async invokeCommand(command, options = [], target) {
      const id = this.#commandId(command);
      return this.#interact(2, { command_id: id, options, target_id: target });
    }
    /** A command object's id; a string is a command id, or else a slash command's name
     * (`"help"`), looked up in `community.commands`. */
    #commandId(command) {
      if (typeof command !== "string") return command.command_id;
      const known = this.community.commands;
      if (known.has(command)) return command;
      const named = [...known.values()].filter((c) => c.name === command && (c.type ?? 1) === 1);
      if (named.length === 1) return named[0].command_id;
      if (named.length > 1) {
        throw bad(`more than one bot has /${command}: give its command object or id`);
      }
      if (/^[A-Za-z0-9_-]{22}$/.test(command)) return command;
      throw bad(`no command /${command} here`);
    }
    /** Clicks a button, or chooses `values` in a select, of bot message `message` (its id). */
    click(message, customId, values) {
      return this.#interact(3, { message_id: message, custom_id: customId, values: values ?? [] });
    }
    /** Asks for suggestions for the option marked `focused: true`; they come as `autocomplete`. */
    async autocomplete(command, options) {
      const id = this.#commandId(command);
      return this.#interact(4, { command_id: id, options });
    }
    /** Submits a modal a bot opened (`modalOpen`): `modal` is that event's `interaction`;
     * `components`: `[{ custom_id, value? , values? }]`. */
    submitModal(modal, customId, components) {
      return this.#interact(5, { modal_id: modal, custom_id: customId, components });
    }
    /** `"text"`, `"announcement"`, `"voice"`, `"category"`, `"forum"` or `"stage"`. */
    get type() {
      return this.data?.kind?.t ?? "text";
    }
    get topic() {
      return this.data?.topic ?? null;
    }
    /** Unread: events the host reported above this client's cursor (tiered push). While
     * another channel is viewed (`client.setViewing`), the host sends this one's only as
     * counts and mentions; viewing it reads them and brings this back to 0. */
    get unread() {
      return this.community.data?.unread?.[this.id] ?? 0;
    }

    /** Unread posts the host counted (`activity.counts`): messages, not events. */
    get unreadPosts() {
      return this.community.data?.unread_posts?.[this.id] ?? 0;
    }

    /** Of `unreadPosts`, those that mention this member. */
    get unreadMentions() {
      return this.community.data?.unread_mentions?.[this.id] ?? 0;
    }
    /** A voice channel's capacity: its `user_limit` capped by the host's `mesh_max` (from
     * its welcome); `null` for another kind, or while the host's welcome named no voice. */
    get voiceCapacity() {
      if (!this.isVoice()) return null;
      const mesh = this.community.data?.voice_mesh_max;
      if (mesh == null) return null;
      const limit = this.data?.user_limit;
      return limit == null ? mesh : Math.min(limit, mesh);
    }
    /** A voice channel's Opus bitrate in bits per second (everyone in it encodes at it; the
     * host's default unless a manager set one); `null` for another kind. */
    get bitrate() {
      return this.isVoice() ? (this.data?.bitrate ?? null) : null;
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
    /** typing: `"named"`, `"anonymous"` or `"off"` (who sees that someone is typing here). */
    get typingMode() {
      return this.client.raw.typingMode(this.community.id, this.id);
    }
    /** typing: who else is typing now: `{ kind: "named", member_ids }`, `{ kind:
     * "anonymous", count }` (3 = three or more), or `null`. */
    get typing() {
      return this.client.raw.typing(this.community.id, this.id);
    }
    /** typing: says this member is typing; `false` (nothing sent) where typing is `off`.
     * Calling it on every keystroke is fine: the host forwards one per 3 s. */
    startTyping() {
      return this.client.raw.startTyping(this.community.id, this.id);
    }
    /** typing: says this member stopped typing here; call it when the draft becomes empty or
     * the composer loses focus (sending the message ends it on its own). Others stop seeing it
     * at once instead of after the host's 6 s. */
    stopTyping() {
      return this.client.raw.stopTyping(this.community.id, this.id);
    }
    /** Posts through the outbox and returns its `pending` number at once: text, or `{
     * content, reply, mentions, allowedMentions, stickers }` as `send` takes them. The post
     * is stored before it leaves, waits while the community is not connected, survives a
     * restart, and is posted once; its outcome is the `messageSent` or `messageSendFailed`
     * event with that number (`client.outbox()` shows where it is). Files and embeds are
     * refused: they go through `send`. */
    sendPending(options) {
      const o = messageOptions(options);
      if (o.files?.length || o.embeds?.length || o.linkPreview != null) {
        throw bad("the outbox carries text, a reply, mentions and stickers; send files and embeds with send()");
      }
      const content = o.content ?? "";
      const body = { content };
      const reply = o.reply ? (o.reply.id ?? o.reply) : null;
      if (reply) body.reply_to = reply;
      const mentions = mentionsBody(o, content, bad);
      if (mentions) body.mentions = mentions;
      const stickers = stickerIdsFor(this.community, o.stickers, bad);
      if (stickers.length) body.sticker_ids = stickers;
      return now(() => this.client.raw.sendPending(this.community.id, this.id, body));
    }
    /** About `limit` messages around sequence `sequence` (`messages.around`). */
    historyAround(sequence, limit = 50) {
      return this.messages.around(sequence, limit);
    }
    /** typing: says this client views this channel, so others' typing here reaches it (the
     * host forwards typing only to viewers). One channel per community; `client.setViewing(
     * community, null)` clears it. */
    view() {
      return this.client.raw.setViewing(this.community.id, this.id);
    }
    /** typing: sets who sees typing here (`MANAGE_CHANNELS`): `"named"`, `"anonymous"` or
     * `"off"`. */
    async setTypingMode(mode) {
      await call(this.client.raw.command(this.community.id, this.id, "channel.update", { typing: mode }));
      this.client._fresh();
    }
    /** Sets a voice channel's Opus bitrate in bits per second, 8000 to 128000
     * (`MANAGE_CHANNELS`); `null` goes back to the host's default. Everyone in the channel
     * encodes at it from then on. */
    async setBitrate(bitrate) {
      await call(this.client.raw.command(this.community.id, this.id, "channel.update", { bitrate: bitrate ?? null }));
      this.client._fresh();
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
     * Posts a message: a string, an EmbedBuilder, or `{ content, embeds, files, reply,
     * mentions, allowedMentions, stickers }` where each file is `{ name, data, contentType? }` (`data` a
     * Uint8Array, an ArrayBuffer or a Blob) or a Blob, and `reply` a Message. Embeds and files
     * are checked first; then each file and embed picture is uploaded once, one after
     * another (`onUploadProgress` tells how far), and one message names them all. Only `mentions` (`{ everyone, members, roles }`) and `allowedMentions`
     * (`{ parse, users, roles }`, applied to the mentions the content shows) notify anyone.
     */
    async send(options) {
      const o = messageOptions(options);
      const content = o.content ?? "";
      const mentions = mentionsBody(o, content, bad);
      const stickers = stickerIdsFor(this.community, o.stickers, bad);
      const raw = this.client.raw;
      const c = this.community.id;
      const p = plan(o);
      if (p.embeds.length) now(() => raw.checkEmbeds(c, fill(p.embeds, p.uploads.map(() => PLACEHOLDER))));
      const ids = [];
      for (const f of p.uploads) {
        const bytes = await bytesOf(f.data);
        const progress = uploadProgress(o.onUploadProgress, f.numbers, bytes.byteLength);
        const options = { ...(f.hints ?? {}), keep: o.keep === true, onProgress: progress.step };
        progress.start();
        ids.push(await call(raw.upload(c, this.id, bytes, f.name, f.contentType ?? null, options)));
        progress.end();
      }
      const embeds = fill(p.embeds, ids);
      const attachments = [...ids];
      for (const e of embeds) {
        for (const slot of SLOTS) {
          const id = getSlot(e, slot);
          if (id && !attachments.includes(id)) attachments.push(id);
        }
      }
      const reply = o.reply ? (o.reply.id ?? o.reply) : null;
      const body = { content };
      if (embeds.length) body.embeds = embeds;
      if (attachments.length) body.attachments = attachments;
      if (reply) body.reply_to = reply;
      if (mentions) body.mentions = mentions;
      if (stickers.length) body.sticker_ids = stickers;
      const sent = await call(raw.sendMessageWith(c, this.id, body));
      // Its mentions are the ones asked for; the host may have dropped some (`messageCreate`
      // and history say which it kept).
      return new Message(this, {
        message_id: sent.message_id,
        sequence: sent.sequence,
        timestamp: sent.timestamp,
        content,
        embeds,
        author: this.community.data?.me,
        reply_to: reply,
        mentions,
        sticker_ids: stickers,
      });
    }
    /** Joins this voice channel; see VoiceConnection. `options`: `{ track, selfMute,
     * selfDeaf, allowDirect, consent }` (`track` in browsers; Node.js and Bun send with `play`
     * or `sendAudio`). `consent` is the most revealing `ice_policy` (`"relay"`, `"all"`,
     * `"direct"`) the user agreed to join under on this host (`community.voicePolicy`, from
     * its welcome): without it, or under a host that reveals more, the join rejects with code
     * `voice_consent`, its `policy` and the `question` to ask, before the host hears of it
     * (specification §8.12); ask, then join again with that `consent`. */
    async join(options = {}) {
      if (!this.isVoice()) throw new ZaunError({ code: "voice", detail: "not a voice channel" });
      await prepareVoice();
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
      this.community.client._fresh(this.community.id);
      return this.community.members;
    }
    /** Loads the members of `ids` (ids or `Member`s) the cache does not hold, 100 per request
     * (zaun-host 0.11.0's `member.get_many`; an older host rejects with
     * `UNSUPPORTED_COMMAND`): the authors and mentions on screen, without loading everyone.
     * Resolves with the members it loaded. */
    async fetchById(ids) {
      const want = [...ids].map((m) => (typeof m === "string" ? m : m.id));
      const got = await call(this.community.client.raw.fetchMembersById(this.community.id, want));
      this.community.client._fresh(this.community.id);
      return this.#of(got);
    }
    /** The members whose display name starts with `query` (ignoring case), at most `limit`
     * (1–200), as the host finds them; they go into the cache too. */
    async search(query, { limit = 25 } = {}) {
      const got = await call(this.community.client.raw.searchMembers(this.community.id, query, limit));
      this.community.client._fresh(this.community.id);
      return this.#of(got);
    }
    #of(ids) {
      const out = new MemberManager(this.community);
      for (const id of ids) out.set(id, new Member(this.community, id));
      return out;
    }
    /** The members who joined after `since` (ms since the epoch, or a Date), oldest first:
     * who came in a raid. */
    async fetchJoinedAfter(since) {
      const ms = since instanceof Date ? since.getTime() : Number(since);
      const ids = await call(this.community.client.raw.fetchMembersJoinedAfter(this.community.id, ms));
      this.community.client._fresh(this.community.id);
      const out = new MemberManager(this.community);
      for (const id of ids) out.set(id, new Member(this.community, id));
      return out;
    }
    /** Bans up to 100 members at once (`Member`s or ids), each checked on its own: resolves
     * with `{ banned: [{ member_id, ban_id }], refused: [{ member_id, reason }] }`, `reason`
     * being `self`, `hierarchy`, `not_found` or `already_banned`. `options`: `{ reason,
     * deleteMessagesSeconds = 0, revokeInvites = true }`. */
    ban(members, { reason = null, deleteMessagesSeconds = 0, revokeInvites = true } = {}) {
      const ids = [...members].map((m) => (typeof m === "string" ? m : m.id));
      return this.community._command("member.ban", {
        member_ids: ids,
        reason: reason ?? undefined,
        delete_messages_s: deleteMessagesSeconds,
        revoke_invites: revokeInvites,
      });
    }
  }
  MemberManager.Plain = Collection;

  /** A page of a search: `hits` (each `{ message, before, after, highlights }`, highlights
   * as UTF-16 `[start, end)` ranges of `message.content`), `total` (exact up to 1 000),
   * `totalCapped` and `next()`. */
  class SearchResults {
    #body;
    #next;
    constructor(community, body, page) {
      this.community = community;
      this.#body = body;
      this.#next = page.next ?? null;
      this.total = page.total;
      this.totalCapped = page.total_capped;
      const message = (m) => (m ? new Message(new Channel(community, m.channel_id), m) : null);
      this.hits = page.hits.map((h) => ({
        message: message(h.message),
        before: message(h.before),
        after: message(h.after),
        highlights: utf16Ranges(h.message.content ?? "", h.highlights ?? []),
      }));
    }
    /** `"42"`, or `"1000+"` past what the host counts. */
    get totalLabel() {
      return `${this.total}${this.totalCapped ? "+" : ""}`;
    }
    get hasMore() {
      return this.#next != null;
    }
    /** The next page, or `null` after the last. */
    async next() {
      if (this.#next == null) return null;
      return this.community.search({ ...this.#body, cursor: this.#next });
    }
  }

  class Community extends Base {
    constructor(client, id) {
      super(client);
      this.id = id;
    }
    /** The cache as plain data. `members` and `presences` are copied only when read: in a
     * large community they are most of it. */
    get data() {
      return this.client._info(this.id);
    }
    /** Repairs this community's connection now: a new ratchet with its host (SimpleX's "fix
     * connection"), then a new hello. The client also repairs by itself after a minute without
     * the host's welcome. `connectionRepairing` follows, and `connectionRepaired` once it works. */
    async repairConnection() {
      await call(this.client.raw.repairConnection(this.id));
    }
    /** How this community's connection is doing, for a "connection details" view and logs;
     * `null` without a connection. */
    connectionDetails() {
      return this.client.raw.connectionDetails(this.id);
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
    /** Admitted members, bots included, as the host last said (zaun-host 0.11.0); `null`
     * before, or from an older host. */
    get memberCount() {
      return this.client._info(this.id)?.member_count ?? null;
    }
    /** Members not offline, as the host last said (zaun-host 0.11.0); `null` before. */
    get onlineCount() {
      return this.client._info(this.id)?.online_count ?? null;
    }
    /** The host's voice `ice_policy` (`"relay"`, `"all"`, `"direct"`) from its welcome: ask the
     * user with `voiceConsentText` before the first join. `null` while the host's welcome
     * named no voice (not heard yet, or voice is off there). */
    get voicePolicy() {
      return this.data?.voice_policy ?? null;
    }
    /** How long a relay-only file stays fetchable, seconds, from the host's welcome; `null`
     * before one. */
    get relayTtlSeconds() {
      return this.data?.attachments?.relay_ttl_s ?? null;
    }
    /** Whether the host keeps files at all (`send({ keep: true })`, `Attachment.keep()`). */
    get keepsFiles() {
      return this.data?.attachments?.keep ?? false;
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
    /** As the owner: `{ held, exported_at }`, whether this store holds the recovery key and
     * when it was last exported (`null`: never, so ask the user to). */
    recoveryStatus() {
      return this.client.raw.recoveryStatus(this.id);
    }
    /** As the owner: the recovery key as text, to keep offline and apart from this device.
     * It is the only way to replace a lost or stolen root key (`recoverRoot`). */
    exportRecoveryKey() {
      return this.client.raw.exportRecoveryKey(this.id);
    }
    /** As the owner: deletes the recovery key from this store; refused unless it was
     * exported, or `{ force: true }`. Rotating then needs its exported text. */
    forgetRecoveryKey({ force = false } = {}) {
      this.client.raw.forgetRecoveryKey(this.id, force);
    }
    /** As the owner: rotates the root key to the recovery key (its exported `text`, or the one
     * held here) and publishes the next descriptor revision; a fresh recovery key is kept
     * here, not yet exported. Recovers a lost or stolen root key. Resolves with the revision. */
    recoverRoot(text = null) {
      return call(this.client.raw.recoverRoot(this.id, text ?? undefined));
    }
    /** As the owner: approves the export bundle whose manifest hash `zaun-host export`
     * printed; the JSON for the new host's `zaun-host import --approval FILE`. */
    approveExport(manifestHash) {
      return this.client.raw.approveExport(this.id, manifestHash);
    }
    /** Searches this community's messages this member may read (`message.search`): `query` is
     * a search bar's text (`"from:ada has:link notes"`; names from the cache, days in this
     * machine's time zone) or a protocol body; `options` adds `sort`, `limit`, … Resolves with
     * a `SearchResults`; rejects with code `search` for a filter that names no one or that
     * Zaun lacks, or the host's `QUERY_TIMEOUT` / `RATE_LIMITED` (`category: "search"`). */
    async search(query, options = {}) {
      let body;
      if (typeof query === "string") {
        await ready();
        try {
          body = searchBody(raw.parseSearch(query), this.data ?? {}, options);
        } catch (e) {
          throw e instanceof Error ? e : new ZaunError(e);
        }
      } else {
        body = { ...query, ...options };
      }
      const page = await call(this.client.raw.searchMessages(this.id, body));
      return new SearchResults(this, body, page);
    }
    /** Sends any command by name and resolves with its response body. */
    _command(name, body, channel = null) {
      return call(this.client.raw.command(this.id, channel ?? undefined, name, body));
    }
    /** Bot commands in this community, as last heard (each with its `bot_id`). */
    get commands() {
      const out = new Collection();
      for (const [id, c] of Object.entries(this.data?.commands ?? {})) out.set(id, c);
      return out;
    }
    /** Installed bots' public cards, as last heard. */
    get bots() {
      const out = new Collection();
      for (const [id, b] of Object.entries(this.data?.bots ?? {})) out.set(id, b);
      return out;
    }
    /** Every bot's card from the host (the owner and bot managers also get each one's full request). */
    async fetchBots() {
      return (await this._command("bot.list", {})).bots;
    }
    /** One bot's card from the host. */
    bot(botId) {
      return this._command("bot.get", { bot_id: botId });
    }
    /** presence: every member not offline, with what they are doing. */
    get presences() {
      const all = this.client._presences(this.id) ?? {};
      return Object.values(all).map((p) => ({
        member: new Member(this, p.member_id),
        status: p.status?.t ?? "offline",
        activity: p.activity ?? null,
      }));
    }
    /** Sets this member's custom status here; no text and no emoji clears it. */
    setStatusText(text, { emoji, expiresAt } = {}) {
      return this._command("member.status.set", {
        text: text ?? undefined,
        emoji: emoji ?? undefined,
        expires_at: expiresAt instanceof Date ? expiresAt.getTime() : (expiresAt ?? undefined),
      });
    }
    /** ManageBots (the owner always): installs the `.zbot` uploaded as attachment `pkg`; `grants`: `{ permissions?,
     * capabilities? }`, absent for everything the manifest asks within the host's ceiling.
     * `source`: `{ catalog, signature, history? }`, the registry it was verified against
     * (`catalog` and `history` are attachment ids of the uploaded files), so the host can
     * confirm where the bot came from. Each of those files must be kept on the host:
     * `raw.upload(…, { keep: true })`; a relay-only one is refused (`CONFLICT`,
     * `invalid_state`). */
    installBot(pkg, { grants, rolePosition, source } = {}) {
      return this._command("bot.install", {
        package: pkg, grants, role_position: rolePosition, source: sourceOf(source),
      });
    }
    /** ManageBots (the owner always): a newer package of the same publisher, with its registry `source` if any. */
    updateBot(botId, pkg, { source } = {}) {
      return this._command("bot.update", { bot_id: botId, package: pkg, source: sourceOf(source) });
    }
    /** ManageBots (the owner always): replaces a bot's grants (approves a waiting update when it covers it). */
    grantBot(botId, { permissions, capabilities } = {}) {
      const bits = permissions == null ? undefined : Permissions.resolve(permissions).toString();
      return this._command("bot.grant", { bot_id: botId, permissions: bits, capabilities });
    }
    enableBot(botId) {
      return this._command("bot.enable", { bot_id: botId });
    }
    disableBot(botId) {
      return this._command("bot.disable", { bot_id: botId });
    }
    /** ManageBots (the owner always): removes a bot, its role and commands, and its data unless `keepData`. */
    async removeBot(botId, { keepData = false } = {}) {
      await this._command("bot.remove", { bot_id: botId, delete_data: !keepData });
    }
    /** ManageBots (the owner always): sets or clears (`null`, back to the default) the values of settings bot
     * `bot` (a card or its id) declares in its card's `config`; resolves with every value
     * the owner has set, a secret one as `"••••"`. */
    async configureBot(bot, values = {}) {
      const set = {};
      const unset = [];
      for (const [key, value] of Object.entries(values ?? {})) {
        if (value == null) unset.push(key);
        else set[key] = String(value);
      }
      const body = { bot_id: typeof bot === "string" ? bot : bot.bot_id };
      if (Object.keys(set).length) body.set = set;
      if (unset.length) body.unset = unset;
      return (await this._command("bot.configure", body)).values;
    }
    /** ManageBots (the owner always): the values set for a bot's settings (secrets as `"••••"`); a key not
     * there uses its card's `default`. */
    botConfig(bot) {
      return this.configureBot(bot);
    }
    /** ManageBots (the owner always): marks `member` (connected over SimpleX) as an external bot. */
    registerBot(member, name) {
      const id = typeof member === "string" ? member : member.id;
      return this._command("bot.register", { member_id: id, name });
    }
    /** As a bot: replaces this bot's commands (CommandBuilders or wire objects); resolves
     * with them as the host keeps them (with ids). */
    async setCommands(commands) {
      return (await this._command("command.set", { commands: commands.map(ui.json) })).commands;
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
    /** This member's camera and screen tracks, and what stops each when it ends. */
    #video = new Map();
    constructor(channel, raw) {
      super(channel.client);
      this.channel = channel;
      this.community = channel.community;
      this.#raw = raw;
    }
    get canSend() {
      return this.#raw.canSend;
    }
    /** The channel's Opus bitrate in bits per second: a browser encodes its track at it; in
     * Node.js and Bun, encode what goes to `sendAudio` or `play` at it. The `bitrate` event
     * says when a channel manager changes it. */
    get bitrate() {
      return this.#raw.bitrate;
    }
    stats() {
      return this.#raw.stats();
    }
    /** `joined`, `updated`, `left`, `connected`, `track` (browsers), `video` (`{member,
     * kind, stream}`: a camera or screen share started, or ended with `stream: null`;
     * browsers), `audio` (`{member, frame}`: an opened Opus frame; Node.js and Bun),
     * `rekeyed`, `bitrate` (`{bitrate}`: the channel's changed), `keyChanged`, `ended`,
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
    /** Browsers: sends `track` (a microphone's, or any audio track), or nothing with null. */
    setTrack(track) {
      this.#raw.setTrack(track ?? null);
    }
    /** Node.js and Bun: sends one Opus packet (48 kHz), sealed for each peer; returns to how
     * many it went (none while muted or before the keys are in place). Call it in real time:
     * one packet per its duration, as `play` does. */
    sendAudio(frame) {
      return this.#raw.sendAudio(frame);
    }
    /** Node.js and Bun: plays an Ogg Opus file (`.opus`; bytes, or a path in Node.js) in real
     * time. Returns `{ finished, stop() }`; `finished` resolves when it ends or is stopped. */
    play(file) {
      let stopped = false;
      let wake = () => {};
      const stop = () => {
        stopped = true;
        wake();
      };
      const finished = (async () => {
        const bytes =
          typeof file === "string" ? await (await import("node:fs/promises")).readFile(file) : file;
        const packets = raw.opusPackets(bytes instanceof Uint8Array ? bytes : new Uint8Array(bytes));
        const start = performance.now();
        let at = 0;
        for (const packet of packets) {
          if (stopped) break;
          const due = start + at / 48;
          const wait = due - performance.now();
          if (wait > 0) await new Promise((ok) => ((wake = ok), setTimeout(ok, wait)));
          if (stopped) break;
          this.#raw.sendAudio(packet);
          at += raw.opusSamples(packet) || 960;
        }
      })();
      // A caller that never awaits `finished` must not crash the process when it fails.
      finished.catch(() => {});
      return { finished, stop };
    }
    /** Announces camera and screen sharing flags only; turning one off also stops what
     * `setVideoTrack` sends for it. */
    async setVideo({ video = null, stream = null } = {}) {
      if (video === false) this.#forget("camera");
      if (stream === false) this.#forget("screen");
      await call(this.#raw.setVideo(video, stream));
    }
    /** Browsers: sends `track` as this member's camera or screen share (sealed for each peer,
     * like audio), or stops it with null. Announces the matching flag first (`self_video` or
     * `self_stream`); rejects with the host's error (`FORBIDDEN` without the Video
     * permission) and sends nothing. A track that ends (the browser's "Stop sharing", an
     * unplugged camera) stops the share as `null` would. */
    async setVideoTrack(kind, track) {
      if (kind !== "camera" && kind !== "screen") {
        throw new ZaunError({ code: "voice", detail: 'kind is "camera" or "screen"' });
      }
      if (track != null && track.kind !== "video") {
        throw new ZaunError({ code: "voice", detail: "not a video track" });
      }
      this.#forget(kind);
      await call(this.#raw.setVideoTrack(kind, track ?? null));
      if (!track) return;
      const ended = () => {
        if (this.#video.get(kind)?.track !== track) return;
        this.setVideoTrack(kind, null).catch(() => {});
      };
      track.addEventListener("ended", ended);
      this.#video.set(kind, { track, ended });
    }
    #forget(kind) {
      const v = this.#video.get(kind);
      if (!v) return;
      v.track.removeEventListener("ended", v.ended);
      this.#video.delete(kind);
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
  /** A bot message body from text or `{ content, embeds, components, attachments, flags,
   * ephemeral, mentions, allowedMentions }`. Embeds here are their data (pictures must be
   * attachment ids). Mentions are named as `send` names them; `allowedMentions` reads the
   * `content` given here (none on an edit that keeps its text, which then names nobody). */
  function botBody(options) {
    const o = typeof options === "string" ? { content: options } : { ...(options ?? {}) };
    const out = {};
    if (o.content != null) out.content = String(o.content);
    if (o.embeds) out.embeds = o.embeds.map((e) => (e instanceof EmbedBuilder ? e.data : ui.json(e)));
    if (o.components) out.components = o.components.map(ui.json);
    if (o.attachments) out.attachments = o.attachments;
    const mentions = mentionsBody(o, o.content ?? "", bad);
    if (mentions) out.mentions = mentions;
    let flags = o.flags ?? 0;
    if (o.ephemeral) flags |= ui.MessageFlags.Ephemeral;
    if (flags) out.flags = flags;
    return out;
  }

  /** As a bot: someone used one of this bot's commands, components or modals. Answer within
   * 3 s (`reply`, `defer`, …); follow-ups and edits work for 15 minutes. */
  class Interaction extends Base {
    constructor(community, data) {
      super(community.client);
      this.community = community;
      this.data = data;
      this.id = data.interaction_id;
      /** InteractionType: 2 command, 3 component, 4 autocomplete, 5 modal submit. */
      this.type = data.type;
      this.channel = new Channel(community, data.channel_id);
      this.member = new Member(community, data.member?.member_id);
    }
    get commandName() {
      return this.data.data?.name ?? null;
    }
    get options() {
      return this.data.data?.options ?? [];
    }
    /** The value of option `name` (top level, or inside the subcommand). */
    option(name) {
      const find = (list) => {
        for (const o of list ?? []) {
          if (o.name === name) return o.value;
          const inner = find(o.options);
          if (inner !== undefined) return inner;
        }
        return undefined;
      };
      return find(this.options) ?? null;
    }
    get customId() {
      return this.data.data?.custom_id ?? null;
    }
    /** A select's chosen values. */
    get values() {
      return this.data.data?.values ?? [];
    }
    /** A submitted modal input's text by `custom_id`. */
    field(customId) {
      return (this.data.data?.components ?? []).find((c) => c.custom_id === customId)?.value ?? null;
    }
    respond(type, data) {
      return this.community._command("interaction.respond", { interaction_id: this.id, type, data });
    }
    /** A message in the channel, or only to the invoker with `{ ephemeral: true }`. */
    async reply(options) {
      return this.respond(4, botBody(options));
    }
    /** "Thinking…" now; the message later with `editReply`. */
    defer({ ephemeral = false } = {}) {
      return this.respond(5, ephemeral ? { flags: ui.MessageFlags.Ephemeral } : {});
    }
    /** Acknowledges a component click without a visible change yet. */
    deferUpdate() {
      return this.respond(6);
    }
    /** Edits the message holding the clicked component. */
    async update(options) {
      return this.respond(7, botBody(options));
    }
    /** Autocomplete suggestions: `[{ name, value }]`, up to 25. */
    autocomplete(choices) {
      return this.respond(8, { choices });
    }
    /** Opens a modal (a ModalBuilder or `{ custom_id, title, components }`). */
    showModal(modal) {
      return this.respond(9, ui.json(modal));
    }
    /** Another message after the answer (up to 10). */
    async followUp(options) {
      return this.community._command("interaction.followup", { interaction_id: this.id, ...botBody(options) });
    }
    /** Edits the answer; ends a deferred "thinking…". */
    async editReply(options) {
      await this.community._command("interaction.original.edit", { interaction_id: this.id, ...botBody(options) });
    }
    async deleteReply() {
      await this.community._command("interaction.original.delete", { interaction_id: this.id });
    }
  }

  const UPDATES = {
    "channel.pins_updated": "pinsUpdated",
    "member.banned": "memberBanned",
    "member.unbanned": "memberUnbanned",
    "invite.created": "inviteCreated",
    "invite.used": "inviteUsed",
    "automod.rules_updated": "automodRulesUpdated",
    "automod.alert": "automodAlert",
    "safety.alert": "safetyAlert",
    "command.permissions_updated": "commandPermissionsUpdated",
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
    "command.updated": "commandsUpdate",
    "bot.updated": "botUpdate",
    "bot.removed": "botRemove",
    "interaction.created": "interactionCreate",
    "interaction.message": "interactionReply",
    "interaction.modal": "modalOpen",
    "interaction.autocomplete": "autocomplete",
    "interaction.failed": "interactionFail",
    "signal.typing": "typingStart",
    "signal.presence": "presenceUpdate",
    "attachment.updated": "attachmentUpdate",
    "expression.created": "expressionCreate",
    "expression.updated": "expressionUpdate",
    "expression.deleted": "expressionDelete",
  };

  class Client {
    /** This SDK supports sender-made link previews. */
    get linkEmbeds() { return true; }
    /** This SDK sends and shows end-to-end encrypted camera and screen video in voice
     * (`VoiceConnection.setVideoTrack`, the `video` event); whether this browser can is
     * `videoSupport()`. */
    get voiceVideo() { return true; }
    /** This SDK reports a community's connection problems (`connectionProblem`,
     * `connectionRepairing`, `connectionBroken`, `connectionRepaired`), repairs them by itself,
     * and has `Community.repairConnection()` and `Community.connectionDetails()`. */
    get connectionRepair() { return true; }
    #raw;
    #handlers = new Map();
    #snapshots = new Map();
    #infos = new Map();
    #members = new Map();
    #presences = new Map();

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
      // An event changes the cache of its own community only; `change` (the store was
      // written) changes no cache.
      const on = (name, f) => rawClient.on(name, (v) => {
        if (typeof v?.community === "string") this._fresh(v.community);
        else if (name !== "change") this._fresh();
        f(v);
      });
      on("ready", ({ community }) => this.#emit("ready", this.community(community)));
      on("apps", ({ community }) => this.#emit("appsReady", this.community(community)));
      on("presences", ({ community }) => this.#emit("presencesReady", this.community(community)));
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
      on("hostNotDelegated", ({ community }) => this.#emit("hostNotDelegated", this.community(community)));
      on("connectionProblem", ({ community, problem }) =>
        this.#emit("connectionProblem", { community: this.community(community), problem }),
      );
      on("connectionRepairing", ({ community, manual, attempt }) =>
        this.#emit("connectionRepairing", { community: this.community(community), manual, attempt }),
      );
      on("connectionBroken", ({ community, detail }) =>
        this.#emit("connectionBroken", { community: this.community(community), detail }),
      );
      on("connectionRepaired", ({ community }) => this.#emit("connectionRepaired", this.community(community)));
      on("downloadProgress", ({ community, attachment, received, total }) =>
        this.#emit("downloadProgress", { community: this.community(community), attachment, received, total }),
      );
      on("resync", ({ community, channel }) => {
        const c = this.community(community);
        this.#emit("channelResync", new Channel(c, channel));
      });
      for (const name of ["offline", "online", "warning"]) on(name, (v) => this.#emit(name, v));
      // Rate limits: the hold as is (ids as strings), so the app can count down to `until`.
      for (const name of ["rateLimited", "rateLimitCleared"]) on(name, (h) => this.#emit(name, h));
      // DM: dmCreate(channel, recipient), dmDelete(channel).
      dmEvents(on, this, { Channel, Member });
    }

    /** DM: emits a DM event from dm.mjs. */
    _emitDm(name, ...args) {
      this.#emit(name, ...args);
    }

    /** The WebAssembly client underneath, which takes ids. */
    /**
     * presence: sets this member's status (`"online"`, `"idle"`, `"dnd"`, `"invisible"`) and
     * activity in every community; `false` when either is not valid. At most one change per
     * 3 s is shown; the latest wins.
     */
    setPresence(status, activity = null) {
      return this.#raw.setPresence(status, activity);
    }
    /**
     * typing: which channel this client views in `community` (a `Community` or its id), or
     * `null` for none (say while the page is hidden). The host forwards typing only to
     * members viewing the channel and tells no one else; the latest view is said again after
     * each reconnection. `false` when an id is not valid.
     */
    setViewing(community, channel) {
      const c = typeof community === "string" ? community : community?.id;
      const ch = channel == null ? null : typeof channel === "string" ? channel : channel.id;
      return this.#raw.setViewing(c, ch);
    }
    /** The posts on their way and the failed ones (`channel.sendPending`), oldest first. */
    outbox() {
      return this.#raw.outbox();
    }
    /** The rate limit holds in force now, of `community` (a `Community` or its id) or of
     * every community. */
    rateLimits(community = null) {
      const c = community == null ? undefined : typeof community === "string" ? community : community.id;
      return this.#raw.rateLimits(c);
    }
    /** Sends failed post `pending` again, as a new post. */
    retryPost(pending) {
      return call(this.#raw.retryPost(pending));
    }
    /** Drops failed post `pending` from the outbox. */
    discardPost(pending) {
      return call(this.#raw.discardPost(pending));
    }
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
        case "pinsUpdated":
          return this.#emit(name, { community, channel: community.channel(e.channel_id ?? u.channel), ...e });
        case "memberBanned":
        case "memberUnbanned":
        case "inviteCreated":
        case "inviteUsed":
        case "automodRulesUpdated":
        case "automodAlert":
        case "safetyAlert":
        case "commandPermissionsUpdated":
          return this.#emit(name, { community, channel, actor, data: e });
        case "messageUpdate":
          return this.#emit(name, new Message(channel, { ...e, author: u.actor, partial: true }));
        case "attachmentUpdate":
          return this.#emit(name, { community, channel, data: e });
        case "messageDelete":
          return this.#emit(name, new Message(channel, { ...e, partial: true }), actor);
        case "messageDeleteBulk":
          return this.#emit(
            name,
            e.message_ids.map((id) => new Message(channel, { message_id: id, partial: true })),
            channel,
          );
        case "messageReactionAdd":
        case "messageReactionRemove":
          return this.#emit(
            name,
            { emoji: e.emoji, message: new Message(channel, { message_id: e.message_id, partial: true }) },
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
        case "presenceUpdate":
          // presence: what everyone sees now (offline members leave `community.presences`),
          // one event per member of the host's list.
          for (const p of e.presences ?? []) {
            this.#emit(name, {
              member: new Member(community, p.member_id),
              status: p.status?.t ?? "offline",
              activity: p.activity ?? null,
            });
          }
          return;
        case "typingStart": {
          // typing: names in a named channel, only a count (3 = three or more) in an anonymous one.
          const ch = new Channel(community, e.channel_id ?? u.channel);
          const ids = e.member_ids ?? [];
          // The host's whole list, replacing the one before; empty (count 0) when nobody
          // types. A list older than the one shown never gets here.
          return this.#emit(name, {
            channel: ch,
            anonymous: e.count != null,
            count: e.count ?? ids.length,
            members: ids.map((id) => new Member(community, id)),
            seq: e.typing_seq ?? 0,
          });
        }
        case "voiceStateUpdate": {
          const p = e.participant ?? e;
          const left = u.type === "voice.left";
          // A leave says why, and nothing about mute or deafen: those are null then.
          const flag = (v) => (left ? null : (v ?? false));
          return this.#emit(name, {
            member: new Member(community, p.member_id),
            channel: e.channel_id ? new Channel(community, e.channel_id) : channel,
            joined: u.type === "voice.joined",
            left,
            reason: left ? (e.reason ?? null) : null,
            movedTo: left && e.moved_to ? new Channel(community, e.moved_to) : null,
            selfMute: flag(p.self_mute),
            selfVideo: flag(p.self_video),
            selfStream: flag(p.self_stream),
            selfDeaf: flag(p.self_deaf),
            serverMute: flag(p.server_mute),
            serverDeaf: flag(p.server_deaf),
          });
        }
        case "commandsUpdate":
          return this.#emit(name, community, e.bot_id);
        case "botUpdate":
          return this.#emit(name, community, e);
        case "expressionCreate":
        case "expressionUpdate":
          return this.#emit(name, community, e.expression);
        case "expressionDelete":
          return this.#emit(name, community, e.expression_id, e.kind?.t ?? null);
        case "botRemove":
          return this.#emit(name, community, e.bot_id, new Member(community, e.member_id));
        case "interactionCreate":
          return this.#emit(name, new Interaction(community, e));
        case "interactionReply":
          // Ephemeral: only this member sees it and nothing keeps it; key it by message_id.
          return this.#emit(name, {
            community, channel, interaction: e.interaction_id, op: e.op,
            message: e.message && channel ? new Message(channel, e.message) : null,
            data: e.message ?? null,
          });
        case "modalOpen":
          return this.#emit(name, {
            community, channel, interaction: e.interaction_id, customId: e.custom_id,
            title: e.title, components: e.components ?? [],
          });
        case "autocomplete":
          return this.#emit(name, { community, channel, interaction: e.interaction_id, choices: e.choices ?? [] });
        case "interactionFail":
          return this.#emit(name, { community, channel, interaction: e.interaction_id, reason: e.reason });
        default:
          return undefined;
      }
    }

    /** Forgets the cache copies of community `id` (of every community without one), after
     * anything that may have changed them. */
    _fresh(id) {
      for (const memo of [this.#snapshots, this.#infos, this.#members, this.#presences]) {
        if (id === undefined) memo.clear();
        else memo.delete(id);
      }
    }
    _snapshot(id) {
      if (!this.#snapshots.has(id)) this.#snapshots.set(id, this.#raw.community(id));
      return this.#snapshots.get(id);
    }
    /** The community without its members and presences: cheap to copy in a large one. */
    _info(id) {
      if (!this.#raw.communityInfo) return this._snapshot(id);
      if (!this.#infos.has(id)) {
        const info = this.#raw.communityInfo(id);
        if (info) {
          Object.defineProperty(info, "members", { enumerable: true, get: () => this._snapshot(id)?.members ?? {} });
          Object.defineProperty(info, "presences", { enumerable: true, get: () => this._presences(id) ?? {} });
        }
        this.#infos.set(id, info);
      }
      return this.#infos.get(id);
    }
    /** One member's data, copied alone (not with every other member). */
    _member(id, member) {
      if (!this.#raw.members) return this._snapshot(id)?.members?.[member] ?? null;
      let held = this.#members.get(id);
      if (!held) this.#members.set(id, (held = new Map()));
      if (!held.has(member)) held.set(member, this.#raw.members(id, [member])[member] ?? null);
      return held.get(member);
    }
    /** The presences by member id. */
    _presences(id) {
      if (!this.#raw.presences) return this._snapshot(id)?.presences;
      if (!this.#presences.has(id)) {
        const by = {};
        for (const p of this.#raw.presences(id) ?? []) by[p.member_id] = p;
        this.#presences.set(id, by);
      }
      return this.#presences.get(id);
    }
  }

  // DM: direct-message calls on Community, Member and Channel.
  withDms({ Community, Channel, Member, call });
  withExpressions({ Community, Channel, Message, call });
  withCommunityTools({ Community, Channel, Message, Member, call, bytesOf, fileOf, typeOf, now });
  const { MessageMentions } = mention.mentionClasses({ Collection, Member, Role });

  /** The question to ask before joining voice under `policy` (`"relay"`, `"all"`,
   * `"direct"`), specification §8.12; `null` for another. */
  /** Parses a search bar's text: `{ tokens, text, typing }` (spans in UTF-16 units), for
   * filter chips and autocomplete. */
  const parseSearch = async (input) => {
    await ready();
    return raw.parseSearch(String(input));
  };
  const voiceConsentText = async (policy) => {
    await ready();
    return raw.voiceConsentText(String(policy)) ?? null;
  };

  return {
    voiceConsentText,
    parseSearch,
    SearchResults,
    Client,
    Community,
    Channel,
    Message,
    Member,
    Role,
    Attachment,
    Embed,
    EmbedBuilder,
    Interaction,
    ...ui,
    VoiceConnection,
    Collection,
    Permissions,
    ZaunError,
    MessageMentions,
    userMention: mention.userMention,
    memberMention: mention.memberMention,
    roleMention: mention.roleMention,
    everyoneMention: mention.everyoneMention,
    parseMentions: mention.parseMentions,
    MentionLimits: mention.MentionLimits,
    emojiMarkup,
    findEmoji,
    RawClient: raw.RawClient,
    SimplexClient: raw.SimplexClient,
    ...registryApi(raw, ready, bytesOf),
  };
}
