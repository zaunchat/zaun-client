// Custom emoji and stickers (specification §8.16): adds the catalogue, uploads (MANAGE_EMOJIS),
// images by hash with blob URLs, sticker messages and `<:name:id>` rendering to the api.mjs
// classes. Images never change under their hash, so a URL made for one is reused for good;
// `releaseExpressionUrls` frees them all.

/** `<:name:id>`, or `<a:name:id>` for an animated emoji: what message text and reactions carry. */
export function emojiMarkup(expression) {
  return `<${expression.animated ? "a" : ""}:${expression.name}:${expression.expression_id}>`;
}

/** Every `<:name:id>` / `<a:name:id>` in `text`: `{ index, length, animated, name, id }`. */
export function findEmoji(text) {
  const out = [];
  for (const m of text.matchAll(/<(a?):([a-z0-9_]{2,32}):([A-Za-z0-9_-]{22})>/g)) {
    out.push({ index: m.index, length: m[0].length, animated: m[1] === "a", name: m[2], id: m[3] });
  }
  return out;
}

/** Most stickers on one message (specification §8.5). */
export const STICKERS_PER_MESSAGE = 3;

/** The ids of `stickers` (ids or Expressions) for `message.send`, checked against
 * `community`'s catalogue as the host checks them: at most 3, none twice, each one of its
 * stickers. `bad` makes the error. */
export function stickerIdsFor(community, stickers, bad) {
  const ids = (stickers ?? []).map((s) => (typeof s === "string" ? s : s?.expression_id));
  if (ids.length > STICKERS_PER_MESSAGE) throw bad(`sticker_ids: at most ${STICKERS_PER_MESSAGE} stickers`);
  ids.forEach((id, i) => {
    if (ids.indexOf(id) !== i) throw bad(`sticker_ids: ${id} twice`);
    const e = community.data?.expressions?.[id];
    if (!e) throw bad(`sticker_ids: ${id} is not a sticker of this community`);
    if (e.kind?.t !== "sticker") throw bad(`sticker_ids: ${id} is an emoji, not a sticker`);
  });
  return ids;
}

/** Patches the classes of one `create()` API; `call` turns a raw promise into the API's. */
export function withExpressions({ Community, Channel, Message, call }) {
  const urls = new Map();
  const raw = (c) => c.client.raw;
  const list = (c, kind) =>
    Object.values(c.data?.expressions ?? {})
      .filter((e) => !kind || e.kind.t === kind)
      .sort((a, b) => a.name.localeCompare(b.name));

  for (const [name, kind] of [["expressions", null], ["emojis", "emoji"], ["stickers", "sticker"]]) {
    Object.defineProperty(Community.prototype, name, {
      /** The catalogue from the cache, by name (plain `Expression` objects). */
      get() {
        return list(this, kind);
      },
    });
  }
  Object.defineProperty(Community.prototype, "expressionQuota", {
    /** The catalogue against the host's limits, from its welcome: `{ emojis, max_emojis,
     * stickers, max_stickers, bytes, max_bytes }` (an image two expressions share counts
     * once), or null before the welcome or on a host that keeps none. */
    get() {
      try {
        return raw(this).expressionQuota(this.id) ?? null;
      } catch {
        return null;
      }
    },
  });
  /** One expression, or null (deleted, or not this community's). */
  Community.prototype.expression = function (id) {
    return this.data?.expressions?.[id] ?? null;
  };
  /** Checks and strips an image as the host will check it: `{ bytes, mime, sha3_256, width,
   * height, animated }`. Resize first (canvas at 128 or 320 px, WebP or PNG). */
  Community.prototype.prepareExpressionImage = function (kind, bytes, mime) {
    return raw(this).prepareExpressionImage(kind, bytes, mime);
  };
  Community.prototype.createEmoji = function (name, bytes, mime) {
    return call(raw(this).createEmoji(this.id, name, bytes, mime));
  };
  /** `{ name, description?, tag?, bytes, mime }`: `tag` (a related Unicode emoji) is optional
   * (zaun-host 0.7.1). */
  Community.prototype.createSticker = function ({ name, description = null, tag = null, bytes, mime }) {
    return call(raw(this).createSticker(this.id, name, description, tag, bytes, mime));
  };
  Community.prototype.renameExpression = function (id, name) {
    return call(raw(this).renameExpression(this.id, id, name));
  };
  /** Any of `{ name, description, tag }`; `null` clears a sticker's description or tag. */
  Community.prototype.updateExpression = function (id, changes) {
    return call(raw(this).updateExpression(this.id, id, changes));
  };
  Community.prototype.deleteExpression = function (id) {
    return call(raw(this).deleteExpression(this.id, id));
  };
  /** The image bytes of `expression` (or its `sha3_256`), cached or fetched. */
  Community.prototype.expressionBytes = function (expression) {
    const hash = typeof expression === "string" ? expression : expression.sha3_256;
    return call(raw(this).expressionBytes(this.id, hash));
  };
  /** A blob URL for `expression`'s image, made once per image. */
  Community.prototype.expressionUrl = async function (expression) {
    const hit = urls.get(expression.sha3_256);
    if (hit) return hit;
    const bytes = await this.expressionBytes(expression);
    const url = URL.createObjectURL(new Blob([bytes], { type: expression.mime }));
    urls.set(expression.sha3_256, url);
    return url;
  };
  /** The blob URL already made for `expression`, at once, or null: for a first paint. */
  Community.prototype.cachedExpressionUrl = function (expression) {
    return urls.get(expression.sha3_256) ?? null;
  };
  /** Fetches every image the cache lacks (call it when idle); resolves with the count. */
  Community.prototype.prefetchExpressions = function () {
    return call(raw(this).prefetchExpressions(this.id));
  };
  /** `text` as `{ t: "text" | "emoji" | "missing", … }` pieces. */
  Community.prototype.renderText = function (text) {
    return raw(this).renderText(this.id, text);
  };
  /** Only emoji and whitespace (27 at most): show them large. */
  Community.prototype.isJumbo = function (text) {
    return raw(this).isJumbo(this.id, text);
  };
  /** Emoji whose names start with `prefix`, for `:name` autocomplete. */
  Community.prototype.emojiAutocomplete = function (prefix, limit = 10) {
    return raw(this).emojiAutocomplete(this.id, prefix, limit);
  };
  Community.prototype.releaseExpressionUrls = function () {
    for (const url of urls.values()) URL.revokeObjectURL(url);
    urls.clear();
  };

  /** Posts up to 3 stickers (ids or Expressions), with optional text: `send({ content,
   * stickers })`. */
  Channel.prototype.sendStickers = function (stickers, content = "") {
    return this.send({ content, stickers });
  };
  Object.defineProperty(Message.prototype, "stickers", {
    /** Each sticker as the catalogue has it; null for a deleted one (show a placeholder). */
    get() {
      return (this.stickerIds ?? []).map((id) => this.community.expression(id));
    },
  });
  /** Reacts with one of the community's emoji (an Expression) or a Unicode emoji. */
  Message.prototype.reactWith = function (emoji) {
    return this.react(typeof emoji === "string" ? emoji : emojiMarkup(emoji));
  };
}
