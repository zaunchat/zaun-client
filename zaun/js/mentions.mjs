// Mentions (specification §8.5): a message names who it notifies in `mentions` (members, roles,
// `@everyone`); the host never reads them from the text, where `<@id>` and `<@&id>` only show
// them. The helpers format and parse that text; MessageMentions is discord.js's
// `message.mentions`, resolved from the community cache.

/** The text that shows `@everyone`. */
export const everyoneMention = "@everyone";
/** Most members, and roles, one message may mention (spec §12). */
export const MentionLimits = Object.freeze({ members: 50, roles: 20 });

const idOf = (x) => (typeof x === "string" ? x : x?.id);
/** The text that shows a member mention, `<@id>` (a Member or its id). */
export const userMention = (member) => `<@${idOf(member)}>`;
/** Same as `userMention`: Zaun calls users members. */
export const memberMention = userMention;
/** The text that shows a role mention, `<@&id>` (a Role or its id). */
export const roleMention = (role) => `<@&${idOf(role)}>`;

const ID = /^[A-Za-z0-9_-]{21}[AQgw]$/;
const TAG = /<@([!&]?)([^<>\s]*)>/g;
/** Whether `id` is a well-formed Zaun id: 16 bytes in unpadded base64url. */
export const isId = (id) => typeof id === "string" && ID.test(id);

const add = (list, id, max = Infinity) => {
  if (list.length < max && !list.includes(id)) list.push(id);
};

/** The mentions `content` shows: `<@id>` (and Discord's `<@!id>`), `<@&id>`, `@everyone`.
 * Each id once, in order, at most 50 members and 20 roles; malformed ids are skipped. */
export function parseMentions(content) {
  const text = String(content ?? "");
  const out = { everyone: text.includes(everyoneMention), members: [], roles: [] };
  for (const [, kind, id] of text.matchAll(TAG)) {
    if (!isId(id)) continue;
    if (kind === "&") add(out.roles, id, MentionLimits.roles);
    else add(out.members, id, MentionLimits.members);
  }
  return out;
}

/**
 * The `mentions` a post sends, or `undefined` for none: `mentions` (`{ everyone, members |
 * users, roles }`, of ids or objects) names them; `allowedMentions`, as in discord.js, lets the
 * mentions the content shows notify: `parse` (`"users"`, `"roles"`, `"everyone"`) for all of a
 * kind, `users` / `roles` for those ids only. Nothing else in the content notifies. `bad`
 * makes the error for too many.
 */
export function mentionsBody(o, content, bad) {
  const out = { everyone: false, members: [], roles: [] };
  let named = false;
  const m = o.mentions;
  if (m) {
    named = true;
    out.everyone = Boolean(m.everyone);
    for (const x of [...(m.members ?? []), ...(m.users ?? [])]) add(out.members, idOf(x));
    for (const x of m.roles ?? []) add(out.roles, idOf(x));
  }
  const a = o.allowedMentions;
  if (a) {
    named = true;
    const parse = a.parse ?? [];
    const shown = parseMentions(content);
    const users = (a.users ?? []).map(idOf);
    const roles = (a.roles ?? []).map(idOf);
    out.everyone ||= parse.includes("everyone") && shown.everyone;
    for (const id of shown.members) if (parse.includes("users") || users.includes(id)) add(out.members, id);
    for (const id of shown.roles) if (parse.includes("roles") || roles.includes(id)) add(out.roles, id);
  }
  if (!named) return undefined;
  if (out.members.length > MentionLimits.members) throw bad(`mentions: at most ${MentionLimits.members} members`);
  if (out.roles.length > MentionLimits.roles) throw bad(`mentions: at most ${MentionLimits.roles} roles`);
  return out;
}

/** The MessageMentions class over one `create()` API's Collection, Member and Role. */
export function mentionClasses({ Collection, Member, Role }) {
  /** Who a message mentions, as the host honoured them (discord.js's `MessageMentions`). */
  class MessageMentions {
    #message;
    constructor(message, data) {
      this.#message = message;
      this.everyone = Boolean(data?.everyone);
      this.memberIds = [...(data?.members ?? [])];
      this.roleIds = [...(data?.roles ?? [])];
    }
    /** The mentioned members, id → Member (partial until the cache has them). */
    get members() {
      const out = new Collection();
      for (const id of this.memberIds) out.set(id, new Member(this.#message.community, id));
      return out;
    }
    /** Same as `members` (discord.js's `mentions.users`). */
    get users() {
      return this.members;
    }
    /** The mentioned roles, id → Role. */
    get roles() {
      const out = new Collection();
      for (const id of this.roleIds) out.set(id, new Role(this.#message.community, id));
      return out;
    }
    /**
     * Whether `target` (a Member, a Role or an id) is mentioned: named itself, by `@everyone`
     * (unless `ignoreEveryone`), or, for a member, by one of its roles as the cache has them
     * (unless `ignoreRoles`).
     */
    has(target, { ignoreEveryone = false, ignoreRoles = false } = {}) {
      const id = idOf(target);
      if (!ignoreEveryone && this.everyone) return true;
      if (this.memberIds.includes(id) || this.roleIds.includes(id)) return true;
      if (ignoreRoles || this.roleIds.length === 0 || target instanceof Role) return false;
      const member = target instanceof Member ? target : new Member(this.#message.community, id);
      return (member.data?.role_ids ?? []).some((r) => this.roleIds.includes(r));
    }
    /** Whether nobody is mentioned. */
    get empty() {
      return !this.everyone && this.memberIds.length === 0 && this.roleIds.length === 0;
    }
    /** The protocol's `{ everyone, members, roles }`. */
    toJSON() {
      return { everyone: this.everyone, members: [...this.memberIds], roles: [...this.roleIds] };
    }
  }
  return { MessageMentions };
}
